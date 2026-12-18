// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Fast resource invariants for the artifact lifecycle architecture.

use archmeld_core::bridge::{import_codegraph_export, BridgeConfig};
use archmeld_core::runtime::{import_trace, runtime_summary, timeline, RuntimeImport};
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::{FileEntry, Store};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;

const PROJECT: &str = "project.resource.invariants";

fn fixture() -> (
    tempfile::TempDir,
    Store,
    String,
    String,
    std::path::PathBuf,
    Vec<FileEntry>,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/app.py"),
        "def main():\n    return helper()\n",
    )
    .unwrap();
    fs::write(root.join("src/util.py"), "def helper():\n    return 1\n").unwrap();
    let mut store = Store::open(dir.path().join("state")).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let captured = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "invariants"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let config = captured.snapshot["config_digest"]
        .as_str()
        .unwrap()
        .to_string();
    (dir, store, captured.snapshot_id, config, root, captured.files)
}

#[test]
fn snapshot_header_is_single_authority_and_derived_files_survive_missing_manifest() {
    let (_dir, mut store, snapshot_id, config, root, files) = fixture();
    let manifest_digest = store
        .snapshot_manifest_digest(PROJECT, &snapshot_id)
        .unwrap()
        .unwrap();
    let state = store.root().to_path_buf();
    let hex = manifest_digest.strip_prefix("sha256:").unwrap();
    let manifest_path = state
        .join("objects")
        .join("sha256")
        .join(&hex[..2])
        .join(&hex[2..]);
    assert!(manifest_path.is_file());
    let conn = rusqlite::Connection::open(state.join("state.sqlite3")).unwrap();
    let (format, payload_json): (String, String) = conn
        .query_row(
            "SELECT payload_format, payload_json FROM snapshots WHERE snapshot_id=?1",
            (&snapshot_id,),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(format, "header-v2");
    assert!(!payload_json.contains("\"files\""));
    let payload = store.snapshot_payload(PROJECT, &snapshot_id).unwrap().unwrap();
    assert_eq!(payload["files"].as_array().unwrap().len(), files.len());
    drop(conn);

    // The SQL files projection remains readable even if the CAS manifest is
    // unavailable, matching the recovery contract used by promotion checks.
    fs::remove_file(&manifest_path).unwrap();
    assert!(store.snapshot_payload(PROJECT, &snapshot_id).unwrap().is_some());

    // Restore a valid manifest via a second fixture snapshot for graph import.
    let (_dir2, mut store2, snap2, cfg2, root2, files2) = fixture();
    let node = json!({
        "type":"node","id":1,"node_type":"Function",
        "properties":{"path":root2.join("src/app.py").to_string_lossy(),"name":"main","line_start":1,"line_end":2}
    });
    let manifest = json!({
        "type":"manifest","format":"archmeld-export-v1","source":"codegraph",
        "version":"0.2.0","node_count":1,"edge_count":0,"iteration":"real-iterators"
    });
    let export = format!("{manifest}\n{node}\n");
    import_codegraph_export(
        &mut store2,
        &BridgeConfig {
            project_id: PROJECT,
            snapshot_id: &snap2,
            config_digest: &cfg2,
            run_id: "run.invariants.1",
            workspace_root: Some(&root2),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &files2,
        &export,
    )
    .unwrap();
    let _ = (root, config);
}

#[test]
fn lazy_graph_reads_are_bounded_and_summaries_do_not_load_chunks() {
    let (_dir, mut store, snapshot_id, config, root, files) = fixture();
    let node = |id: u64, path: &str, name: &str| {
        json!({
            "type":"node","id":id,"node_type":"Function",
            "properties":{"path":root.join(path).to_string_lossy(),"name":name,"line_start":1,"line_end":2}
        })
    };
    let manifest = json!({
        "type":"manifest","format":"archmeld-export-v1","source":"codegraph",
        "version":"0.2.0","node_count":2,"edge_count":1,"iteration":"real-iterators"
    });
    let edge = json!({
        "type":"edge","id":3,"source":1,"target":2,"edge_type":"Calls","properties":{"line":2}
    });
    let export = format!("{manifest}\n{}\n{}\n{}\n", node(1, "src/app.py", "main"), node(2, "src/util.py", "helper"), edge);
    import_codegraph_export(
        &mut store,
        &BridgeConfig {
            project_id: PROJECT,
            snapshot_id: &snapshot_id,
            config_digest: &config,
            run_id: "run.invariants.2",
            workspace_root: Some(&root),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &files,
        &export,
    )
    .unwrap();
    let stats0 = store.graph_read_stats().unwrap();
    assert_eq!(stats0["reads"], 0);
    let ids = store.entity_ids(PROJECT, &snapshot_id).unwrap();
    assert_eq!(ids.len(), 2);
    let misses_before_entity = store.graph_read_stats().unwrap()["misses"].as_u64().unwrap();
    let entity = store.get_entity(PROJECT, &snapshot_id, &ids[0]).unwrap().unwrap();
    assert!(entity["qualified_name"].is_string());
    let misses_after_entity = store.graph_read_stats().unwrap()["misses"].as_u64().unwrap();
    assert!(
        misses_after_entity.saturating_sub(misses_before_entity) <= 1,
        "point lookup should load at most its sidecar after entity_ids: {misses_before_entity} -> {misses_after_entity}"
    );
    let before_summary = store.graph_read_stats().unwrap()["misses"].as_u64().unwrap();
    let languages = store.language_counts(PROJECT, &snapshot_id).unwrap();
    assert_eq!(languages.iter().map(|(_, count)| count).sum::<u64>(), 2);
    assert_eq!(
        store.graph_read_stats().unwrap()["misses"].as_u64().unwrap(),
        before_summary,
        "language summary must not load graph chunks"
    );
    let counts = store.published_counts(PROJECT, &snapshot_id).unwrap();
    assert_eq!(counts.entities, 2);
    assert_eq!(
        store.graph_read_stats().unwrap()["misses"].as_u64().unwrap(),
        before_summary,
        "published counts must not load graph chunks"
    );
    // Cache budget is bounded and can be tightened without touching data.
    store.set_chunk_cache_limit(1024).unwrap();
    let stats = store.graph_read_stats().unwrap();
    assert!(stats["max_bytes"].as_u64().unwrap() >= 1024);
    assert!(stats["bytes"].as_u64().unwrap() <= 1024);
}

fn decode_gzip_json(bytes: &[u8]) -> Value {
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .read_to_end(&mut raw)
        .unwrap();
    serde_json::from_slice(&raw).unwrap()
}

fn import_invariants_trace(
    store: &mut Store,
    snapshot_id: &str,
    config: &str,
    run_id: &str,
    trace: &Value,
) -> Value {
    import_trace(
        store,
        &RuntimeImport {
            project_id: PROJECT,
            run_id,
            snapshot_id: Some(snapshot_id),
            config_digest: config,
            allow_unbound: false,
            scenario_run_id: None,
        },
        trace,
    )
    .unwrap()
}

#[test]
fn runtime_manifest_is_single_authority_and_shares_chunks() {
    let (_dir, mut store, snapshot_id, config, _root, _files) = fixture();
    let trace = json!({
        "version": "1.0",
        "snapshot_id": snapshot_id,
        "config_digest": config,
        "build_identity": {"kind": "normalized", "variant": "invariants"},
        "capture": {"tool": "invariants", "version": "1", "lossy": false, "loss_notes": []},
        "clock": {"kind": "monotonic", "unit": "ns", "origin_ns": "0"},
        "probes": [],
        "spans": [
            {
                "span_id": "span.root",
                "parent_span_id": null,
                "name": "work",
                "kind": "function",
                "start_ns": "100",
                "end_ns": "200",
                "attributes": {},
            },
            {
                "span_id": "span.child",
                "parent_span_id": "span.root",
                "name": "helper",
                "kind": "function",
                "start_ns": "120",
                "end_ns": "180",
                "attributes": {},
            }
        ],
        "links": [],
        "counters": [{
            "counter_id": "metric.calls",
            "name": "calls",
            "unit": "count",
            "samples": [
                {"timestamp_ns": "110", "value": 1},
                {"timestamp_ns": "130", "value": 2}
            ]
        }],
        "states": [],
    });
    let result = import_invariants_trace(
        &mut store,
        &snapshot_id,
        &config,
        "run.invariants.rt.1",
        &trace,
    );
    let digest1 = result["artifact_digest"].as_str().unwrap().to_string();
    assert_eq!(result["span_count"], json!(2));
    assert_eq!(result["metric_count"], json!(1));
    let state = store.root().join("state.sqlite3");
    let conn = rusqlite::Connection::open(&state).unwrap();
    let (format, stored_digest): (String, String) = conn
        .query_row(
            "SELECT artifact_format, artifact_digest FROM runtime_runs
             WHERE project_id=?1 AND run_id=?2",
            (PROJECT, "run.invariants.rt.1"),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(format, "manifest-v2");
    assert_eq!(stored_digest, digest1);
    for table in [
        "runtime_span_chunks",
        "runtime_metric_chunks",
        "runtime_link_chunks",
    ] {
        let count: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE project_id=?1 AND run_id=?2"),
                (PROJECT, "run.invariants.rt.1"),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "{table} must not duplicate manifest chunks");
    }
    let manifest = decode_gzip_json(&store.read_blob_bytes(&digest1).unwrap().unwrap());
    assert_eq!(manifest["schema"], json!("artifact-manifest-v2"));
    assert_eq!(manifest["kind"], json!("runtime_trace_manifest"));
    assert_eq!(manifest["summaries"]["counts"]["metric_samples"], json!(2));
    assert!(manifest["content_digest"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    let chunk_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM artifacts WHERE artifact_kind='runtime_chunk'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(chunk_count > 0, "manifest chunks must be indexed CAS artifacts");

    // A second run with identical spans/metrics shares every chunk.
    let second = import_invariants_trace(
        &mut store,
        &snapshot_id,
        &config,
        "run.invariants.rt.2",
        &trace,
    );
    let digest2 = second["artifact_digest"].as_str().unwrap().to_string();
    assert_ne!(digest1, digest2, "run-specific summaries keep manifests distinct");
    let chunk_count_after: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM artifacts WHERE artifact_kind='runtime_chunk'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        chunk_count_after, chunk_count,
        "unchanged runtime chunks must deduplicate across runs"
    );
    let manifest_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM artifacts WHERE artifact_kind='runtime_trace_manifest'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(manifest_count, 2);
    drop(conn);

    let summary = runtime_summary(&store, PROJECT, "run.invariants.rt.1").unwrap();
    assert_eq!(summary["sample_count"], json!(2));
    assert_eq!(summary["span_count"], json!(2));
    let timeline_value = timeline(&store, PROJECT, "run.invariants.rt.1", None, None, 100).unwrap();
    assert_eq!(timeline_value["artifact_digest"], json!(digest1));
    assert_eq!(timeline_value["spans"].as_array().unwrap().len(), 2);
    assert_eq!(timeline_value["counters"][0]["sample_count"], json!(2));
    assert_eq!(timeline_value["counters"][0]["samples"][1]["value"], json!(2));
}

#[test]
fn export_proof_chunks_share_unchanged_regions_and_round_trip_exact() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("state")).unwrap();
    let lines: Vec<String> = (0..1500)
        .map(|index| {
            json!({
                "type": "node",
                "id": index,
                "node_type": "Function",
                "name": format!("symbol_{index:05}"),
                "path": format!("src/group_{}/file_{index}.py", index / 25),
            })
            .to_string()
        })
        .collect();
    let mut raw = lines.join("\n");
    raw.push('\n');
    let first = store.put_export_proof(raw.as_bytes()).unwrap();
    let first_manifest = decode_gzip_json(&store.read_blob_bytes(&first).unwrap().unwrap());
    assert_eq!(first_manifest["schema"], json!("artifact-manifest-v2"));
    assert_eq!(first_manifest["kind"], json!("export_proof"));
    let first_chunks = first_manifest["chunks"].as_array().unwrap();
    assert!(
        first_chunks.len() > 1,
        "large exports must be split into multiple content-defined chunks"
    );
    assert_eq!(
        store.resolve_export_proof(&first).unwrap(),
        raw.as_bytes(),
        "manifest chunks must round-trip the exact NDJSON bytes"
    );
    let digests = |manifest: &Value| -> BTreeSet<String> {
        manifest["chunks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|chunk| chunk["digest"].as_str().unwrap().to_string())
            .collect()
    };
    let first_digests = digests(&first_manifest);

    let mut changed_lines = lines.clone();
    changed_lines[750] = json!({
        "type": "node",
        "id": 750,
        "node_type": "Function",
        "name": "changed_in_the_middle",
        "path": "src/group_30/file_750.py",
    })
    .to_string();
    let mut changed_raw = changed_lines.join("\n");
    changed_raw.push('\n');
    let second = store.put_export_proof(changed_raw.as_bytes()).unwrap();
    let second_manifest = decode_gzip_json(&store.read_blob_bytes(&second).unwrap().unwrap());
    let second_digests = digests(&second_manifest);
    let shared = first_digests.intersection(&second_digests).count();
    assert!(
        shared >= 2,
        "unchanged export regions must reuse chunk digests: {shared} shared"
    );
    assert_eq!(
        store.resolve_export_proof(&second).unwrap(),
        changed_raw.as_bytes()
    );

    let without_newline = b"{\"type\":\"manifest\"}\n{\"type\":\"node\"}";
    let digest = store.put_export_proof(without_newline).unwrap();
    assert_eq!(store.resolve_export_proof(&digest).unwrap(), without_newline);
    let empty = store.put_export_proof(b"").unwrap();
    assert!(store.resolve_export_proof(&empty).unwrap().is_empty());
}
