// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! AT013/AT014: the CodeGraph NDJSON bridge keeps backend IDs local, keeps
//! unresolved edges visible, and never promotes candidates to resolved calls.

use archmeld_core::bridge::{import_codegraph_export, BridgeConfig};
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::{FileEntry, Store};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const PROJECT: &str = "project.bridge";
const RUN: &str = "run.codegraph.001";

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
    fs::write(root.join("src/app.py"), "def main():\n    return helper()\n").unwrap();
    fs::write(root.join("src/util.py"), "def helper():\n    return 1\n").unwrap();
    let mut store = Store::open(dir.path().join("state")).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let options = SnapshotOptions {
        include_untracked: true,
        ..SnapshotOptions::default()
    };
    let captured = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "test"}),
            environment: json!({"os": "test"}),
        },
        &options,
    )
    .unwrap();
    let config_digest = captured.snapshot["config_digest"]
        .as_str()
        .unwrap()
        .to_string();
    (dir, store, captured.snapshot_id, config_digest, root, captured.files)
}

fn export_with_manifest(nodes: Vec<Value>, edges: Vec<Value>, manifest: Value) -> String {
    let mut lines = vec![manifest.to_string()];
    for node in nodes {
        lines.push(node.to_string());
    }
    for edge in edges {
        lines.push(edge.to_string());
    }
    lines.join("\n") + "\n"
}

fn export(_root: &Path, nodes: Vec<Value>, edges: Vec<Value>) -> String {
    let manifest = json!({
        "type": "manifest",
        "format": "archmeld-export-v1",
        "source": "codegraph",
        "version": "0.2.0",
        "node_count": nodes.len(),
        "edge_count": edges.len(),
        "iteration": "real-iterators",
    });
    export_with_manifest(nodes, edges, manifest)
}

fn manifest_v11(node_count: usize, edge_count: usize, commit: &str) -> Value {
    json!({
        "type": "manifest",
        "format": "archmeld-export-v1",
        "schema_version": "1.1",
        "source": "codegraph",
        "version": "0.2.0",
        "producer_commit": commit,
        "producer_dirty": false,
        "node_count": node_count,
        "edge_count": edge_count,
        "iteration": "real-iterators",
    })
}

fn node(root: &Path, id: u64, node_type: &str, path: &str, name: &str, lines: Option<(u64, u64)>) -> Value {
    let absolute = root.join(path);
    json!({
        "type": "node",
        "id": id,
        "node_type": node_type,
        "properties": {
            "path": absolute.to_string_lossy(),
            "name": name,
            "line_start": lines.map(|(start, _)| start),
            "line_end": lines.map(|(_, end)| end),
        }
    })
}

#[test]
fn import_maps_nodes_and_edges_without_using_backend_ids_as_identity() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let text = export(
        &root,
        vec![
            node(&root, 5, "CodeFile", "src/app.py", "app.py", None),
            node(&root, 9, "Function", "src/app.py", "main", Some((1, 2))),
            node(&root, 12, "Function", "src/util.py", "helper", Some((1, 2))),
        ],
        vec![json!({
            "type": "edge",
            "id": 3,
            "source": 9,
            "target": 12,
            "edge_type": "Calls",
            "properties": {"line": 2}
        })],
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.entities, 3);
    assert_eq!(report.relations, 1);
    assert_eq!(report.diagnostics, 0);
    assert_eq!(report.coverage["state"], "complete");

    let counts = store.published_counts(PROJECT, &snapshot_id).unwrap();
    assert_eq!(counts.entities, 3);
    assert_eq!(counts.relations, 1);
    assert_eq!(counts.evidence, 1);
    assert_eq!(counts.backend_mappings, 3);

    let mapped = store
        .backend_mapping(PROJECT, &snapshot_id, "codegraph", RUN, "9")
        .unwrap()
        .expect("backend mapping");
    assert!(mapped.starts_with("syn."));
    assert!(store.integrity_check().unwrap().is_empty());
}

#[test]
fn unresolved_endpoint_and_heuristic_runtime_edge_stay_visible_but_unimported() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let text = export(
        &root,
        vec![node(&root, 1, "Function", "src/app.py", "main", Some((1, 2)))],
        vec![
            json!({"type":"edge","id":2,"source":1,"target":99,"edge_type":"Calls","properties":{}}),
            json!({"type":"edge","id":3,"source":1,"target":1,"edge_type":"RuntimeCalls","properties":{}}),
        ],
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.entities, 1);
    assert_eq!(report.relations, 0);
    assert_eq!(report.unresolved, 2);
    assert_eq!(report.coverage["state"], "partial");
    let counts = store.published_counts(PROJECT, &snapshot_id).unwrap();
    assert_eq!(counts.relations, 0);
}

#[test]
fn repeated_import_is_idempotent_and_conflicting_payload_is_rejected() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let text = export(
        &root,
        vec![node(&root, 1, "Function", "src/app.py", "main", Some((1, 2)))],
        vec![],
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    import_codegraph_export(&mut store, &config, &files, &text).expect("first");
    let counts_after_first = store.published_counts(PROJECT, &snapshot_id).unwrap();
    // Same run, same bytes: idempotent replay.
    import_codegraph_export(&mut store, &config, &files, &text).expect("idempotent replay");
    assert_eq!(
        counts_after_first,
        store.published_counts(PROJECT, &snapshot_id).unwrap()
    );
    // Same sequence with a different payload must conflict.
    let err = store
        .import_batch(
            &json!({
                "schema_version": "1.0",
                "project_id": PROJECT,
                "snapshot_id": snapshot_id,
                "config_digest": config_digest,
                "run_id": RUN,
                "adapter_id": "codegraph",
                "adapter_version": "0.2.0",
                "sequence": "0",
                "final": true,
                "coverage": {
                    "state": "complete",
                    "scope": "manual",
                    "expected_count": 1,
                    "observed_count": 1,
                    "omitted_count": 0,
                    "unresolved_count": 0,
                    "limitations": []
                },
                "entities": [],
                "evidence": [],
                "relations": [],
                "diagnostics": []
            }),
        )
        .expect_err("different payload for the same sequence must conflict");
    assert!(err.to_string().contains("different payload digest"), "{err}");
}

#[test]
fn legacy_manifest_defaults_to_schema_1_0() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let text = export(
        &root,
        vec![node(&root, 1, "Function", "src/app.py", "main", Some((1, 2)))],
        vec![],
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.export_schema_version, "1.0");
    assert_eq!(report.producer_commit, None);
    assert_eq!(report.producer_dirty, None);
}

#[test]
fn schema_1_1_reports_producer_commit_and_dirty() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let text = export_with_manifest(
        vec![node(&root, 1, "Function", "src/app.py", "main", Some((1, 2)))],
        vec![],
        manifest_v11(1, 0, commit),
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.export_schema_version, "1.1");
    assert_eq!(report.producer_commit.as_deref(), Some(commit));
    assert_eq!(report.producer_dirty, Some(false));
    assert_eq!(report.entities, 1);
}

#[test]
fn unknown_schema_minor_is_accepted() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let mut manifest = manifest_v11(0, 0, "0123456789abcdef0123456789abcdef01234567");
    manifest["schema_version"] = json!("1.9");
    let text = export_with_manifest(vec![], vec![], manifest);
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.export_schema_version, "1.9");
}

#[test]
fn schema_major_two_is_rejected() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let mut manifest = manifest_v11(0, 0, "0123456789abcdef0123456789abcdef01234567");
    manifest["schema_version"] = json!("2.0");
    let text = export_with_manifest(vec![], vec![], manifest);
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let error = import_codegraph_export(&mut store, &config, &files, &text)
        .expect_err("schema major 2 must be rejected");
    assert!(
        error.to_string().contains("schema version 2.0"),
        "unexpected error: {error}"
    );
}

#[test]
fn malformed_producer_commit_is_rejected() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let mut manifest = manifest_v11(0, 0, "0123456789abcdef0123456789abcdef01234567");
    manifest["producer_commit"] = json!("not-a-sha");
    let text = export_with_manifest(vec![], vec![], manifest);
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let error = import_codegraph_export(&mut store, &config, &files, &text)
        .expect_err("invalid producer_commit must be rejected");
    assert!(
        error.to_string().contains("producer_commit"),
        "unexpected error: {error}"
    );
}

#[test]
fn unknown_manifest_fields_are_ignored() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let mut manifest = manifest_v11(1, 0, "0123456789abcdef0123456789abcdef01234567");
    manifest["future_field"] = json!({"additive": true});
    let text = export_with_manifest(
        vec![node(&root, 1, "Function", "src/app.py", "main", Some((1, 2)))],
        vec![],
        manifest,
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &snapshot_id,
        config_digest: &config_digest,
        run_id: RUN,
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    let report = import_codegraph_export(&mut store, &config, &files, &text).expect("import");
    assert_eq!(report.entities, 1);
}

#[test]
fn call_sites_and_producer_resolution_are_preserved_not_promoted() {
    let (_dir, mut store, snapshot_id, config_digest, root, files) = fixture();
    let nodes = vec![
        node(&root, 1, "CodeFile", "src/app.py", "app.py", None),
        node(&root, 2, "CodeFile", "src/util.py", "util.py", None),
        node(&root, 3, "Function", "src/app.py", "main", Some((1, 2))),
        node(&root, 4, "Function", "src/util.py", "helper", Some((1, 2))),
    ];
    let manifest = json!({
        "type": "manifest",
        "format": "archmeld-export-v1",
        "schema_version": "1.2",
        "source": "codegraph",
        "version": "0.2.0",
        "node_count": nodes.len(),
        "edge_count": 3,
        "iteration": "real-iterators",
        "index": {
            "files_total": 2,
            "files_parsed": 2,
            "files_skipped": 0,
            "skipped_by_reason": {},
            "parser_errors": [{
                "path": "src/broken.kt",
                "language": "kotlin",
                "message": "parse failed"
            }],
        }
    });
    let edge = |id: u64, line: u64| {
        json!({
            "type": "edge",
            "id": id,
            "source": 3,
            "target": 4,
            "edge_type": "Calls",
            "properties": {
                "call_site_line": line,
                "is_direct": true,
                "resolved_by": "cross_file_resolution"
            }
        })
    };
    let text = export_with_manifest(nodes, vec![edge(10, 2), edge(11, 2), edge(12, 4)], manifest);
    let report = import_codegraph_export(
        &mut store,
        &BridgeConfig {
            project_id: PROJECT,
            snapshot_id: &snapshot_id,
            config_digest: &config_digest,
            run_id: RUN,
            workspace_root: Some(&root),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &files,
        &text,
    )
    .unwrap();
    assert_eq!(report.relations, 2, "two distinct call sites");
    assert_eq!(report.collapsed_edges, 1, "same-site duplicate is counted");
    assert_eq!(report.relations_with_call_site, 2);
    assert_eq!(
        report.index["parser_errors"][0]["path"],
        "src/broken.kt",
        "the manifest index block must survive import: {report:?}"
    );
    let evidence = store.evidence_payloads(PROJECT, &snapshot_id).unwrap();
    assert_eq!(evidence.len(), 1);
    let artifact_digest = evidence[0]["artifact_digest"].as_str().unwrap();
    let manifest_bytes = store.read_blob_bytes(artifact_digest).unwrap().unwrap();
    assert!(
        manifest_bytes.starts_with(&[0x1f, 0x8b]),
        "export proof manifest must be stored compressed"
    );
    assert_ne!(
        manifest_bytes, text.as_bytes(),
        "export proof must not store the full NDJSON as one blob"
    );
    let restored = store.resolve_export_proof(artifact_digest).unwrap();
    assert_eq!(
        restored,
        text.as_bytes(),
        "export proof manifest must round-trip exactly"
    );
    assert_eq!(evidence[0]["coverage"]["state"], "partial", "{evidence:?}");
    assert!(
        evidence[0]["coverage"]["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item.as_str().unwrap_or("").contains("failed to parse")),
        "{evidence:?}"
    );
    let relations = store.relation_payloads(PROJECT, &snapshot_id).unwrap();
    assert_eq!(relations.len(), 2);
    let mut lines: Vec<u64> = relations
        .iter()
        .map(|relation| relation["call_site"]["line"].as_u64().unwrap())
        .collect();
    lines.sort_unstable();
    assert_eq!(lines, vec![2, 4]);
    for relation in &relations {
        assert_eq!(relation["producer_resolution"], "cross_file_resolution");
        assert_eq!(relation["evidence_scope"], "site");
        assert_eq!(relation["occurrences"], if relation["call_site"]["line"] == 2 { 2 } else { 1 });
        assert!(relation["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|condition| condition == "codegraph-resolved-by:cross_file_resolution"));
        assert_ne!(relation["resolution"], "resolved");
    }
}

#[test]
fn graph_segments_share_unchanged_chunks_across_snapshots() {
    use std::io::Read;
    let (dir, mut store, first_snapshot, config_digest, root, files) = fixture();
    let text = export(
        &root,
        vec![
            node(&root, 5, "CodeFile", "src/app.py", "app.py", None),
            node(&root, 9, "Function", "src/app.py", "main", Some((1, 2))),
            node(&root, 12, "Function", "src/util.py", "helper", Some((1, 2))),
        ],
        vec![json!({
            "type": "edge", "id": 3, "source": 9, "target": 12,
            "edge_type": "Calls", "properties": {"line": 2}
        })],
    );
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &first_snapshot,
        config_digest: &config_digest,
        run_id: "run.segment.one",
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    import_codegraph_export(&mut store, &config, &files, &text).unwrap();

    // A second snapshot with an unrelated added file keeps the indexed files
    // and exported graph identical, while using a different run id.
    fs::write(root.join("src/extra.py"), "EXTRA = 1\n").unwrap();
    let second = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "test"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let second_config = second.snapshot["config_digest"].as_str().unwrap().to_string();
    let config = BridgeConfig {
        project_id: PROJECT,
        snapshot_id: &second.snapshot_id,
        config_digest: &second_config,
        run_id: "run.segment.two",
        workspace_root: Some(&root),
        max_entities_per_batch: 500,
        max_relations_per_batch: 2000,
    };
    import_codegraph_export(&mut store, &config, &second.files, &text).unwrap();

    let state = dir.path().join("state");
    let conn = rusqlite::Connection::open(state.join("state.sqlite3")).unwrap();
    for snapshot in [&first_snapshot, &second.snapshot_id] {
        let graph_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
                (PROJECT, snapshot),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(graph_rows, 1);
        let entity_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entities WHERE project_id=?1 AND snapshot_id=?2",
                (PROJECT, snapshot),
                |row| row.get(0),
            )
            .unwrap();
        let relation_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM relations WHERE project_id=?1 AND snapshot_id=?2",
                (PROJECT, snapshot),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(entity_rows, 0, "base graph must not be copied into rows");
        assert_eq!(relation_rows, 0, "base graph must not be copied into rows");
    }
    let manifest_digest = |snapshot: &str| -> String {
        conn.query_row(
            "SELECT manifest_digest FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
            (PROJECT, snapshot),
            |row| row.get(0),
        )
        .unwrap()
    };
    let read_chunks = |snapshot: &str| -> Vec<String> {
        let manifest_digest = manifest_digest(snapshot);
        let hex = manifest_digest.strip_prefix("sha256:").unwrap();
        let bytes = fs::read(state.join("objects/sha256").join(&hex[..2]).join(&hex[2..])).unwrap();
        let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);
        let mut text = String::new();
        decoder.read_to_string(&mut text).unwrap();
        let manifest: Value = serde_json::from_str(&text).unwrap();
        manifest["entities"]
            .as_array()
            .unwrap()
            .iter()
            .chain(manifest["relations"].as_array().unwrap().iter())
            .map(|entry| entry["digest"].as_str().unwrap().to_string())
            .collect()
    };
    let first_chunks = read_chunks(&first_snapshot);
    let second_chunks = read_chunks(&second.snapshot_id);
    assert!(!first_chunks.is_empty());
    assert_eq!(
        first_chunks, second_chunks,
        "unchanged normalized graph chunks must reuse the same content digests"
    );
    let counts = store.published_counts(PROJECT, &second.snapshot_id).unwrap();
    assert_eq!(counts.entities, 3);
    assert_eq!(counts.relations, 1);
    assert_eq!(counts.evidence, 1);
    assert!(store.integrity_check().unwrap().is_empty());
}
