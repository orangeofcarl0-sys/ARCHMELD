//! Controlled resource measurement for the graph segment/payload rewrite.
//! Run explicitly with `--ignored --nocapture`; the fast lane skips it.
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn make_files(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    for index in 0..120 {
        let body: String = (0..32)
            .map(|line| format!("value_{line} = {index} * 10 + {line}\n"))
            .collect();
        fs::write(root.join(format!("src/f{index:03}.py")), body).unwrap();
    }
}

fn snapshot(
    store: &mut Store,
    project: &str,
    root: &Path,
    tag: &str,
) -> (String, String, std::collections::BTreeMap<String, String>) {
    let captured = capture_snapshot(
        store,
        project,
        root,
        &SnapshotInputs {
            build_config: json!({"variant": "lab"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let config = captured.snapshot["config_digest"].as_str().unwrap().to_string();
    let files = captured
        .files
        .iter()
        .map(|item| (item.path.clone(), item.blob_digest.clone()))
        .collect();
    println!("snapshot {tag}: {}", captured.snapshot_id);
    (captured.snapshot_id, config, files)
}

fn import_graph(
    store: &mut Store,
    project: &str,
    snapshot_id: &str,
    config: &str,
    run_id: &str,
    files: &std::collections::BTreeMap<String, String>,
    change_file0: Option<&str>,
) {
    let file_digest = |index: usize| -> String {
        if index == 0 {
            if let Some(changed) = change_file0 {
                return changed.to_string();
            }
        }
        files.get(&format!("src/f{index:03}.py")).unwrap().clone()
    };
    let evidence_id = format!("evidence.lab.export.{run_id}");
    let artifact = file_digest(0);
    let evidence = json!({
        "id": evidence_id,
        "project_id": project,
        "snapshot_id": snapshot_id,
        "config_digest": config,
        "kind": "syntax",
        "producer": {
            "name": "codegraph",
            "version": "0.21.2",
            "source_ref": "archmeld-export-v1",
            "run_id": run_id,
        },
        "artifact_digest": artifact,
        "locator": "archmeld-export-v1",
        "source_anchor": null,
        "scenario_id": null,
        "runtime_run_id": null,
        "coverage": {
            "state": "complete",
            "scope": "lab synthetic graph",
            "expected_count": 9600,
            "observed_count": 9600,
            "omitted_count": 0,
            "unresolved_count": 0,
            "limitations": []
        },
        "freshness": "current",
    });
    let batch_count = 20usize;
    for batch_index in 0..batch_count {
        let entity_start = batch_index * 480;
        let mut entities = Vec::new();
        for i in entity_start..entity_start + 480 {
            let file_index = i % 120;
            let path = format!("src/f{file_index:03}.py");
            let blob = file_digest(file_index);
            let qn = format!("{path}::func_{i}");
            entities.push(json!({
                "id": format!("syn.lab.{i:064x}"),
                "project_id": project,
                "snapshot_id": snapshot_id,
                "config_digest": config,
                "kind": "symbol",
                "language": "python",
                "qualified_name": qn,
                "anchors": [{
                    "path": path,
                    "blob_digest": blob,
                    "precision": "line_only",
                    "byte_start": null,
                    "byte_end": null,
                    "line_start": 1,
                    "line_end": 1,
                    "encoding": "utf-8"
                }],
                "external": false,
                "role": "source",
                "backend_refs": [{
                    "adapter_id": "codegraph",
                    "run_id": run_id,
                    "backend_id": i.to_string()
                }]
            }));
        }
        let relation_start = 1 + batch_index * 480;
        let relation_end = (1 + (batch_index + 1) * 480).min(9600);
        let mut relations = Vec::new();
        {
            for i in relation_start..relation_end {
                let source = i - 1;
                let target = i;
                let source_file = source % 120;
                let path = format!("src/f{source_file:03}.py");
                let line = ((i % 32) + 1) as u64;
                relations.push(json!({
                    "id": format!("rel.lab.{i:064x}"),
                    "project_id": project,
                    "snapshot_id": snapshot_id,
                    "config_digest": config,
                    "source_id": format!("syn.lab.{source:064x}"),
                    "target_id": format!("syn.lab.{target:064x}"),
                    "kind": "static_call_candidate",
                    "basis": "syntax",
                    "evidence_ids": [evidence_id],
                    "conditions": [
                        "codegraph-edge:Calls",
                        "syntax-only; not a resolved call",
                        "codegraph-producer-resolution:name_match"
                    ],
                    "resolution": "candidate",
                    "call_site": {"path": path, "line": line, "column": null},
                    "occurrences": 1,
                    "producer_resolution": "name_match",
                    "evidence_scope": "site"
                }));
            }
        }
        let batch = json!({
            "schema_version": "1.0",
            "project_id": project,
            "snapshot_id": snapshot_id,
            "config_digest": config,
            "run_id": run_id,
            "adapter_id": "codegraph",
            "adapter_version": "0.21.2",
            "sequence": batch_index.to_string(),
            "final": batch_index + 1 == batch_count,
            "coverage": {
                "state": "complete",
                "scope": "lab synthetic graph",
                "expected_count": 9600,
                "observed_count": 9600,
                "omitted_count": 0,
                "unresolved_count": 0,
                "limitations": []
            },
            "entities": entities,
            "evidence": if batch_index == 0 { vec![evidence.clone()] } else { Vec::<Value>::new() },
            "relations": relations,
            "diagnostics": []
        });
        store.import_batch(&batch).unwrap();
    }
    let counts = store.published_counts(project, snapshot_id).unwrap();
    println!(
        "imported {run_id}: entities={} relations={} evidence={} diagnostics={}",
        counts.entities, counts.relations, counts.evidence, counts.diagnostics
    );
}

fn stats(store: &Store, label: &str) {
    let stats = store.storage_stats().unwrap();
    let counts = store.maintenance_row_counts().unwrap();
    let conn = rusqlite::Connection::open(store.state_root().join("state.sqlite3")).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0))
            .unwrap()
    };
    let graph = count("snapshot_graphs");
    let entity_rows = count("entities");
    let relation_rows = count("relations");
    let evidence_rows = count("evidence");
    println!(
        "{label}: db={} wal={} cas={} freelist={} graphs={} entity_rows={} relation_rows={} evidence_rows={} row_counts={}",
        stats["db_bytes"],
        stats["wal_bytes"],
        stats["cas_bytes"],
        stats["freelist_count"],
        graph,
        entity_rows,
        relation_rows,
        evidence_rows,
        counts
    );
}

#[test]
#[ignore = "controlled resource measurement; run explicitly with --ignored --nocapture"]
fn controlled_resource_lab_measurement() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    make_files(&root);
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    let project = "project.lab";
    store.ensure_project(project, "expedition").unwrap();
    let (first_snapshot, first_config, first_files) = snapshot(&mut store, project, &root, "first");
    import_graph(
        &mut store,
        project,
        &first_snapshot,
        &first_config,
        "run.lab.one",
        &first_files,
        None,
    );
    archmeld_core::storage::compact_storage(&mut store, false).unwrap();
    stats(&store, "after_first");

    // Second snapshot: one file changes; only that file's entity chunk differs.
    let changed_body: String = (0..32)
        .map(|line| format!("value_{line} = 9999 + {line}\n"))
        .collect();
    fs::write(root.join("src/f000.py"), changed_body).unwrap();
    let (second_snapshot, second_config, second_files) =
        snapshot(&mut store, project, &root, "second");
    let changed_digest = second_files.get("src/f000.py").unwrap().clone();
    import_graph(
        &mut store,
        project,
        &second_snapshot,
        &second_config,
        "run.lab.two",
        &first_files,
        Some(&changed_digest),
    );
    archmeld_core::storage::compact_storage(&mut store, false).unwrap();
    stats(&store, "after_second");
    let state_size = std::fs::metadata(state.join("state.sqlite3"))
        .unwrap()
        .len();
    println!("state_file_bytes={state_size}");
    assert!(store.integrity_check().unwrap().is_empty());
}
