// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! B025 / AT056: drift makes affected decisions/plans reviewable without
//! deleting history; a reopened ledger still serves the old snapshot and the
//! prior decision. Backups are consistent and GC is pin-aware.

mod common;

use archmeld_core::bridge::{import_codegraph_export, BridgeConfig};
use archmeld_core::drift::{
    analyze_drift, create_backup, gc, list_drift_reports, pin, record_drift, unpin,
};
use archmeld_core::interpret::{get_claim, propose_claim, review_claim};
use archmeld_core::retention::{configure_retention, list_retention_runs, prune_snapshots, retention_status};
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Mutex;

static EVIDENCE_LOCK: Mutex<()> = Mutex::new(());

fn import_graph(fixture: &mut common::Fixture) -> (String, String) {
    let captured = capture_snapshot(
        &mut fixture.store,
        &fixture.project,
        &fixture.root,
        &SnapshotInputs {
            build_config: fixture.build_config.clone(),
            environment: fixture.environment.clone(),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let node = |id: i64, path: &str, name: &str, line: i64| {
        json!({"type":"node","id":id,"node_type":"Function","properties":{
            "path": fixture.root.join(path).to_string_lossy(),
            "name": name,
            "line_start": line,
            "line_end": line,
        }})
    };
    let nodes = [node(1, "src/a.py", "a", 1), node(2, "src/b.py", "b", 1)];
    let mut lines = vec![json!({
        "type":"manifest","format":"archmeld-export-v1","source":"codegraph",
        "version":"0.2.0","node_count":2,"edge_count":1,"iteration":"real-iterators"
    })
    .to_string()];
    for node in &nodes {
        lines.push(node.to_string());
    }
    lines.push(
        json!({"type":"edge","id":1,"source":1,"target":2,"edge_type":"Calls","properties":{"line":2}})
            .to_string(),
    );
    let export = format!("{}\n", lines.join("\n"));
    import_codegraph_export(
        &mut fixture.store,
        &BridgeConfig {
            project_id: &fixture.project,
            snapshot_id: &fixture.snapshot_id,
            config_digest: &fixture.config_digest,
            run_id: "run.drift",
            workspace_root: Some(&fixture.root),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &captured.files,
        &export,
    )
    .unwrap();
    let entity_id = fixture
        .store
        .entity_ids(&fixture.project, &fixture.snapshot_id)
        .unwrap()
        .into_iter()
        .find(|id| {
            fixture
                .store
                .get_entity(&fixture.project, &fixture.snapshot_id, id)
                .unwrap()
                .and_then(|entity| entity["qualified_name"].as_str().map(str::to_string))
                .is_some_and(|name| name.ends_with("::a"))
        })
        .unwrap();
    (entity_id, "evidence.codegraph.export.run.drift".to_string())
}

#[test]
fn drift_is_reported_and_old_snapshot_and_decisions_survive_restart() {
    let mut fixture = common::setup("b025-drift");
    let (entity_id, evidence_id) = import_graph(&mut fixture);
    let claim = json!({
        "id": "claim.b025.interface",
        "project_id": fixture.project,
        "snapshot_id": fixture.snapshot_id,
        "claim_type": "decision",
        "text": "a.py exposes the stable helper interface.",
        "status": "proposed",
        "support_ids": [evidence_id],
        "counterevidence_ids": [],
        "scope": "src/a.py",
        "producer": {"name":"human","version":"manual-1","source_ref":"note","run_id":"run.drift"},
        "unresolved_questions": [],
    });
    let proposed = propose_claim(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "claim": claim,
            "expected_revision": 1,
            "idempotency_key": "claim-drift-1",
        }),
    )
    .unwrap();
    let claim_id = proposed["id"].as_str().unwrap().to_string();
    review_claim(
        &mut fixture.store,
        &fixture.project,
        &claim_id,
        1,
        "accepted",
        "the interface is used by b",
        &json!({"name": "operator"}),
        &[evidence_id.clone()],
        &[],
        "review-drift-1",
    )
    .unwrap();
    common::approved_plan(&mut fixture, "plan.b025.drift", &["src/a.py"]);

    // Back up while decisions are intact and verify the backup reopens.
    let backup_dir = fixture._dir.path().join("backup");
    let backup = create_backup(&mut fixture.store, &fixture.project, &backup_dir).unwrap();
    assert_eq!(backup["verified"], true);
    let backup_store = Store::open(&backup_dir).unwrap();
    assert_eq!(
        get_claim(&backup_store, &fixture.project, &claim_id).unwrap()["status"],
        "accepted"
    );
    assert!(backup_store
        .get_entity(&fixture.project, &fixture.snapshot_id, &entity_id)
        .unwrap()
        .is_some());

    // The public interface changes under the base snapshot.
    common::write_file(
        &fixture.root,
        "src/a.py",
        "def a1(renamed: int):\n    return b()\n",
    );
    let report = analyze_drift(
        &fixture.store,
        &fixture.project,
        &fixture.snapshot_id,
        &fixture.root,
        None,
    )
    .unwrap();
    assert_eq!(report["state"], "changed");
    assert_eq!(report["needs_review"], true);
    assert!(report["changed"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["path"] == "src/a.py"));
    assert!(report["affected_entities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["entity_id"] == entity_id));
    assert!(!report["affected_relations"].as_array().unwrap().is_empty());
    assert!(report["affected_claims"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["claim_id"] == claim_id));
    assert!(report["stale_plans"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["plan_id"] == "plan.b025.drift"));
    assert_eq!(report["source_mutation"], "none");
    assert_eq!(report["history_mutation"], "none");

    let new_snapshot = capture_snapshot(
        &mut fixture.store,
        &fixture.project,
        &fixture.root,
        &SnapshotInputs {
            build_config: fixture.build_config.clone(),
            environment: fixture.environment.clone(),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    assert_ne!(new_snapshot.snapshot_id, fixture.snapshot_id);
    let recorded = record_drift(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "base_snapshot_id": fixture.snapshot_id,
            "workspace_handle": fixture.handle,
            "new_snapshot_id": new_snapshot.snapshot_id,
            "idempotency_key": "drift-record-1",
        }),
    )
    .unwrap();
    assert_eq!(recorded["summary"]["state"], "changed");
    let repeated = record_drift(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "base_snapshot_id": fixture.snapshot_id,
            "workspace_handle": fixture.handle,
            "new_snapshot_id": new_snapshot.snapshot_id,
            "idempotency_key": "drift-record-1",
        }),
    )
    .unwrap();
    assert_eq!(repeated["report_id"], recorded["report_id"]);
    let reports = list_drift_reports(&fixture.store, &fixture.project).unwrap();
    assert_eq!(
        reports
            .iter()
            .filter(|report| report["report_id"] == recorded["report_id"])
            .count(),
        1
    );

    // Restart: close the store and reopen the same ledger.
    let project = fixture.project.clone();
    let base_snapshot = fixture.snapshot_id.clone();
    let state_dir = fixture._dir.path().join("state");
    drop(fixture.store);
    let mut store = Store::open(&state_dir).unwrap();
    let old_entity = store
        .get_entity(&project, &base_snapshot, &entity_id)
        .unwrap()
        .expect("old snapshot entity survives");
    assert_eq!(old_entity["id"], entity_id);
    let old_claim = get_claim(&store, &project, &claim_id).unwrap();
    assert_eq!(old_claim["status"], "accepted");
    assert_eq!(old_claim["support_ids"][0], evidence_id);
    let reports = list_drift_reports(&store, &project).unwrap();
    assert!(!reports.is_empty());
    assert_eq!(
        reports[0]["summary"]["new_snapshot_id"],
        new_snapshot.snapshot_id
    );
    assert!(store
        .latest_snapshot_id(&project)
        .unwrap()
        .is_some_and(|latest| latest == new_snapshot.snapshot_id));

    // GC: an unreferenced blob is a candidate, a pin protects it, and the
    // snapshot manifest stays referenced.
    let orphan = store
        .put_blob(b"orphan-object-b025", "application/octet-stream")
        .unwrap();
    let dry = gc(&mut store, true).unwrap();
    assert!(dry["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["digest"] == orphan));
    let manifest = store
        .snapshot_manifest_digest(&project, &base_snapshot)
        .unwrap()
        .unwrap();
    assert!(!dry["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["digest"] == manifest));
    pin(
        &mut store,
        &json!({"project_id": project, "pin_id": "pin.orphan", "kind": "object", "target": orphan}),
    )
    .unwrap();
    let pinned = gc(&mut store, true).unwrap();
    assert!(!pinned["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["digest"] == orphan));
    unpin(&mut store, &project, "pin.orphan").unwrap();
    let swept = gc(&mut store, false).unwrap();
    assert!(swept["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["digest"] == orphan));
    assert!(!store.blob_exists(&orphan).unwrap());
    assert!(store.integrity_check().unwrap().is_empty());
    write_evidence(
        &report,
        &recorded,
        &backup,
        &swept,
        &project,
        &base_snapshot,
        &entity_id,
        &claim_id,
    );
}

fn write_evidence(
    report: &Value,
    recorded: &Value,
    backup: &Value,
    swept: &Value,
    project: &str,
    base_snapshot: &str,
    entity_id: &str,
    claim_id: &str,
) {
    if std::env::var("ARCHMELD_WRITE_EVIDENCE").ok().as_deref() != Some("1") {
        return;
    }
    let _guard = EVIDENCE_LOCK.lock().unwrap();
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/evidence/B025-drift-recovery.json");
    let mut root = if path.exists() {
        serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };
    root["generated_by"] = json!("crates/archmeld-core/tests/drift_recovery.rs");
    root["platform"] = json!(std::env::consts::OS);
    root["acceptance"]["AT056"] = json!({
        "status": "passed",
        "base_snapshot_id": base_snapshot,
        "new_snapshot_id": recorded["summary"]["new_snapshot_id"],
        "drift": report,
        "recorded_report_id": recorded["report_id"],
        "old_snapshot_entity_still_queryable": entity_id,
        "claim_decision_preserved": claim_id,
        "reopened_ledger": true,
        "backup": backup,
        "gc": swept,
        "project_id": project,
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string_pretty(&root).unwrap() + "
").unwrap();
}

fn capture_after_change(
    fixture: &mut common::Fixture,
    content: &str,
) -> (String, Option<Value>) {
    fs::write(fixture.root.join("src/a.py"), content).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let captured = capture_snapshot(
        &mut fixture.store,
        &fixture.project,
        &fixture.root,
        &SnapshotInputs {
            build_config: fixture.build_config.clone(),
            environment: fixture.environment.clone(),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    (captured.snapshot_id, captured.retention)
}

fn capture_for_index(
    fixture: &mut common::Fixture,
    content: &str,
) -> archmeld_core::snapshot::CapturedSnapshot {
    fs::write(fixture.root.join("src/a.py"), content).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    capture_snapshot(
        &mut fixture.store,
        &fixture.project,
        &fixture.root,
        &SnapshotInputs {
            build_config: fixture.build_config.clone(),
            environment: fixture.environment.clone(),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap()
}

fn export_nodes(fixture: &common::Fixture, names: &[String]) -> String {
    let path = fixture.root.join("src/a.py");
    let mut lines = vec![json!({
        "type": "manifest",
        "format": "archmeld-export-v1",
        "source": "codegraph",
        "version": "0.2.0",
        "node_count": names.len(),
        "edge_count": 0,
        "iteration": "real-iterators"
    })
    .to_string()];
    for (index, name) in names.iter().enumerate() {
        lines.push(
            json!({
                "type": "node",
                "id": index + 1,
                "node_type": "Function",
                "properties": {
                    "path": path.to_string_lossy(),
                    "name": name,
                    "line_start": 1,
                    "line_end": 1,
                }
            })
            .to_string(),
        );
    }
    format!("{}\n", lines.join("\n"))
}

fn import_node_names(
    fixture: &mut common::Fixture,
    captured: &archmeld_core::snapshot::CapturedSnapshot,
    run_id: &str,
    names: &[String],
) -> Result<archmeld_core::bridge::BridgeReport, archmeld_core::CoreError> {
    let config_digest = captured.snapshot["config_digest"]
        .as_str()
        .unwrap()
        .to_string();
    let export = export_nodes(fixture, names);
    import_codegraph_export(
        &mut fixture.store,
        &BridgeConfig {
            project_id: &fixture.project,
            snapshot_id: &captured.snapshot_id,
            config_digest: &config_digest,
            run_id,
            workspace_root: Some(&fixture.root),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &captured.files,
        &export,
    )
}

fn export_artifact_digest(
    fixture: &common::Fixture,
    snapshot_id: &str,
    run_id: &str,
) -> String {
    let evidence_id = format!("evidence.codegraph.export.{run_id}");
    fixture
        .store
        .evidence_payloads(&fixture.project, snapshot_id)
        .unwrap()
        .into_iter()
        .find(|item| item["id"] == evidence_id)
        .expect("imported bridge evidence exists")
        ["artifact_digest"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn syntax_evidence_snapshot_is_prunable_and_its_export_is_collectable() {
    let mut fixture = common::setup("p0-evidence-retention");
    let captured = capture_for_index(&mut fixture, "VALUE = 21\n");
    import_node_names(
        &mut fixture,
        &captured,
        "run.retention.old",
        &["a_old".to_string()],
    )
    .unwrap();
    let old_artifact = export_artifact_digest(&fixture, &captured.snapshot_id, "run.retention.old");
    assert!(fixture.store.blob_exists(&old_artifact).unwrap());
    assert_eq!(
        fixture
            .store
            .storage_stats()
            .unwrap()["freelist_count"]
            .as_i64()
            .unwrap(),
        0,
        "bridge import must reclaim staging free pages"
    );

    let latest = capture_for_index(&mut fixture, "VALUE = 22\n");
    import_node_names(
        &mut fixture,
        &latest,
        "run.retention.new",
        &["a_new".to_string()],
    )
    .unwrap();
    let new_artifact = export_artifact_digest(&fixture, &latest.snapshot_id, "run.retention.new");
    let old_manifest = {
        let conn = rusqlite::Connection::open(fixture.store.root().join("state.sqlite3")).unwrap();
        conn.query_row(
            "SELECT manifest_digest FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
            (fixture.project.as_str(), captured.snapshot_id.as_str()),
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    assert!(fixture.store.blob_exists(&old_manifest).unwrap());

    let pruned = prune_snapshots(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 1,
            "dry_run": false,
        }),
    )
    .unwrap();
    assert!(
        pruned["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["snapshot_id"] == captured.snapshot_id),
        "syntax evidence must not pin an old indexed snapshot: {pruned}"
    );
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &captured.snapshot_id)
        .unwrap()
        .is_none());
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &latest.snapshot_id)
        .unwrap()
        .is_some());

    gc(&mut fixture.store, false).unwrap();
    assert!(
        !fixture.store.blob_exists(&old_artifact).unwrap(),
        "the deleted snapshot's export blob must be collectable"
    );
    assert!(
        !fixture.store.blob_exists(&old_manifest).unwrap(),
        "the deleted snapshot's graph segment manifest must be collectable"
    );
    assert!(
        fixture.store.blob_exists(&new_artifact).unwrap(),
        "the retained snapshot's export blob must remain rooted"
    );
    assert!(fixture.store.integrity_check().unwrap().is_empty());
}

#[test]
fn failed_multibatch_import_aborts_staging_and_does_not_pin_retention() {
    let mut fixture = common::setup("p0-import-abort");
    let names: Vec<String> = (0..600).map(|index| format!("fn_{index}")).collect();
    let old = capture_for_index(&mut fixture, "VALUE = 31\n");
    import_node_names(&mut fixture, &old, "run.abort.good", &names).unwrap();
    assert_eq!(
        fixture
            .store
            .published_counts(&fixture.project, &old.snapshot_id)
            .unwrap()
            .entities,
        600
    );

    let error = import_node_names(&mut fixture, &old, "run.abort.bad", &names)
        .expect_err("re-importing the same snapshot with a different run must conflict");
    assert!(error.to_string().contains("different payload"), "{error}");
    assert_eq!(
        fixture
            .store
            .generation_status(&fixture.project, &old.snapshot_id, "codegraph", "run.abort.bad")
            .unwrap()
            .as_deref(),
        Some("failed")
    );

    let latest = capture_for_index(&mut fixture, "VALUE = 32\n");
    import_node_names(
        &mut fixture,
        &latest,
        "run.abort.latest",
        &["latest".to_string()],
    )
    .unwrap();
    let pruned = prune_snapshots(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 1,
            "dry_run": false,
        }),
    )
    .unwrap();
    assert!(
        pruned["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["snapshot_id"] == old.snapshot_id),
        "aborted import must not leave active_import/staging pins: {pruned}"
    );
    assert!(fixture.store.integrity_check().unwrap().is_empty());
}

#[test]
fn count_based_retention_preserves_referenced_history_and_honors_pins() {
    let mut fixture = common::setup("b025-retention");
    let initial = fixture.snapshot_id.clone();
    let status = configure_retention(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 2,
            "auto_prune": false,
        }),
    )
    .unwrap();
    assert_eq!(status["keep_snapshots"], 2);
    assert_eq!(status["auto_prune"], false);

    let (s1, _) = capture_after_change(&mut fixture, "VALUE = 11\n");
    let (s2, _) = capture_after_change(&mut fixture, "VALUE = 12\n");
    let (s3, _) = capture_after_change(&mut fixture, "VALUE = 13\n");
    assert_ne!(s1, s2);
    assert_ne!(s2, s3);

    let dry_run = prune_snapshots(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 2,
            "dry_run": true,
        }),
    )
    .unwrap();
    assert_eq!(dry_run["kept_count"], 2);
    assert_eq!(dry_run["candidate_count"], 1);
    assert_eq!(dry_run["deleted_count"], 0);
    assert_eq!(dry_run["candidates"][0]["snapshot_id"], s1);
    let retained = dry_run["retained"].as_array().unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0]["snapshot_id"], initial);
    let reasons: Vec<&str> = retained[0]["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        reasons.contains(&"plan") || reasons.contains(&"architecture"),
        "{reasons:?}"
    );
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s1)
        .unwrap()
        .is_some());

    let applied = prune_snapshots(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 2,
            "dry_run": false,
        }),
    )
    .unwrap();
    assert_eq!(applied["deleted_count"], 1);
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s1)
        .unwrap()
        .is_none());
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &initial)
        .unwrap()
        .is_some());
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s3)
        .unwrap()
        .is_some());

    // A pin wins over the count policy even when the snapshot is old.
    pin(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "pin_id": "pin.s2",
            "kind": "snapshot",
            "target": s2,
        }),
    )
    .unwrap();
    configure_retention(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 2,
            "auto_prune": true,
        }),
    )
    .unwrap();
    let (s4, retention) = capture_after_change(&mut fixture, "VALUE = 14\n");
    let retention = retention.expect("auto_prune was enabled");
    assert_eq!(retention["mode"], "automatic");
    assert_eq!(retention["deleted_count"], 0);
    let pinned_retained = retention["retained"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["snapshot_id"] == s2)
        .unwrap();
    assert!(pinned_retained["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "pinned"));
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s2)
        .unwrap()
        .is_some());

    // After unpinning, the next capture prunes both unreferenced old
    // snapshots automatically; the architecture-referenced snapshot stays.
    unpin(&mut fixture.store, &fixture.project, "pin.s2").unwrap();
    let (s5, retention) = capture_after_change(&mut fixture, "VALUE = 15\n");
    let retention = retention.expect("auto_prune is still enabled");
    assert_eq!(retention["mode"], "automatic");
    assert_eq!(retention["deleted_count"], 2);
    for old in [&s2, &s3] {
        assert!(
            fixture
                .store
                .snapshot_payload(&fixture.project, old)
                .unwrap()
                .is_none(),
            "{old} should be pruned"
        );
    }
    for kept in [&initial, &s4, &s5] {
        assert!(
            fixture
                .store
                .snapshot_payload(&fixture.project, kept)
                .unwrap()
                .is_some(),
            "{kept} should be retained"
        );
    }
    let runs = list_retention_runs(&fixture.store, &fixture.project).unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0]["mode"], "automatic");
    assert_eq!(runs[0]["deleted_count"], 2);
    assert_eq!(runs[1]["mode"], "automatic");
    assert_eq!(runs[1]["deleted_count"], 0);
    assert_eq!(runs[2]["mode"], "manual");
    assert_eq!(runs[2]["deleted_count"], 1);
    assert!(fixture.store.integrity_check().unwrap().is_empty());

    write_retention_evidence(
        &fixture,
        json!({
            "initial_snapshot_id": initial,
            "kept_latest_two": [s5, s4],
            "dry_run": dry_run,
            "manual_delete": applied,
            "pinned_auto_run": retention,
            "runs": runs,
            "project_id": fixture.project,
        }),
    );
}

fn write_retention_evidence(fixture: &common::Fixture, case: Value) {
    if std::env::var("ARCHMELD_WRITE_EVIDENCE").ok().as_deref() != Some("1") {
        return;
    }
    let _guard = EVIDENCE_LOCK.lock().unwrap();
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/evidence/B025-drift-recovery.json");
    let mut root = if path.exists() {
        serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };
    root["generated_by"] = json!("crates/archmeld-core/tests/drift_recovery.rs");
    root["platform"] = json!(std::env::consts::OS);
    root["acceptance"]["AT057"] = json!({
        "status": "passed",
        "fixture": fixture.project,
        "retention": case,
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string_pretty(&root).unwrap() + "\n").unwrap();
}

#[test]
fn gc_keeps_artifacts_referenced_only_by_artifact_refs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("state")).unwrap();
    store.ensure_project("project.gc.refs", "expedition").unwrap();
    let digest = store
        .put_blob(b"artifact-ref-only", "application/octet-stream")
        .unwrap();
    {
        let conn = rusqlite::Connection::open(store.state_root().join("state.sqlite3")).unwrap();
        conn.execute(
            "INSERT INTO artifact_refs (owner_type,owner_id,digest) VALUES ('test','owner',?1)",
            (&digest,),
        )
        .unwrap();
    }

    let dry = gc(&mut store, true).unwrap();
    assert!(
        !dry["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["digest"] == digest),
        "{dry}"
    );
    let swept = gc(&mut store, false).unwrap();
    assert_eq!(swept["deleted_count"], 0, "{swept}");
    assert!(store.blob_exists(&digest).unwrap());

    {
        let conn = rusqlite::Connection::open(store.state_root().join("state.sqlite3")).unwrap();
        conn.execute("DELETE FROM artifact_refs WHERE digest=?1", (&digest,))
            .unwrap();
    }
    let swept = gc(&mut store, false).unwrap();
    assert_eq!(swept["deleted_count"], 1, "{swept}");
    assert!(!store.blob_exists(&digest).unwrap());
}

#[test]
fn retention_deletes_entities_before_snapshot() {
    let mut fixture = common::setup("b025-retention-entities");
    let (s1, _) = capture_after_change(&mut fixture, "VALUE = 101\n");
    let (s2, _) = capture_after_change(&mut fixture, "VALUE = 102\n");
    let files = fixture
        .store
        .snapshot_file_digests(&fixture.project, &s1)
        .unwrap();
    let (path, digest) = files.iter().next().expect("snapshot has a file");
    let batch = json!({
        "schema_version": "1.0",
        "project_id": fixture.project,
        "snapshot_id": s1,
        "config_digest": fixture.config_digest,
        "run_id": "run.retention.entities",
        "adapter_id": "fixture.retention",
        "adapter_version": "1",
        "sequence": "0",
        "final": true,
        "coverage": {
            "state": "complete",
            "scope": "retention entity fixture",
            "expected_count": 1,
            "observed_count": 1,
            "omitted_count": 0,
            "unresolved_count": 0,
            "limitations": [],
        },
        "entities": [{
            "id": "entity.retention.1",
            "project_id": fixture.project,
            "snapshot_id": s1,
            "config_digest": fixture.config_digest,
            "kind": "symbol",
            "language": "python",
            "qualified_name": "retention.entity",
            "anchors": [{
                "path": path,
                "blob_digest": digest,
                "precision": "line_only",
                "byte_start": null,
                "byte_end": null,
                "line_start": 1,
                "line_end": 1,
                "encoding": "utf-8",
            }],
            "external": false,
            "backend_refs": [],
        }],
        "evidence": [],
        "relations": [],
        "diagnostics": [],
    });
    fixture.store.import_batch(&batch).unwrap();
    assert_eq!(
        fixture
            .store
            .entity_ids(&fixture.project, &s1)
            .unwrap()
            .len(),
        1
    );

    configure_retention(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 1,
            "auto_prune": false,
        }),
    )
    .unwrap();
    let pruned = prune_snapshots(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "keep_snapshots": 1,
            "dry_run": false,
        }),
    )
    .unwrap();
    assert!(
        pruned["deleted_count"].as_u64().unwrap() >= 1,
        "retention should delete the entity-bearing snapshot: {pruned}"
    );
    assert!(
        fixture
            .store
            .entity_ids(&fixture.project, &s1)
            .unwrap()
            .is_empty(),
        "entities must be deleted before snapshots"
    );
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s1)
        .unwrap()
        .is_none());
    assert!(fixture
        .store
        .snapshot_payload(&fixture.project, &s2)
        .unwrap()
        .is_some());
}

#[test]
fn gc_grace_skips_recent_objects_and_records_an_audit_run() {
    let mut fixture = common::setup("d3-gc-grace");
    let orphan = fixture
        .store
        .put_blob(b"orphan bytes for d3 gc", "text/plain")
        .unwrap();
    let dry = archmeld_core::drift::gc_with_options(
        &mut fixture.store,
        archmeld_core::drift::GcOptions {
            dry_run: true,
            grace_seconds: 3_600,
        },
    )
    .unwrap();
    assert!(dry["skipped_recent"].as_u64().unwrap() >= 1, "{dry}");
    assert_eq!(dry["candidate_count"], 0, "{dry}");

    let applied = archmeld_core::drift::gc_with_options(
        &mut fixture.store,
        archmeld_core::drift::GcOptions {
            dry_run: false,
            grace_seconds: 0,
        },
    )
    .unwrap();
    assert!(
        applied["deleted_count"].as_u64().unwrap() >= 1,
        "{applied}"
    );
    assert!(!fixture.store.blob_exists(&orphan).unwrap());
    assert!(
        applied["freed_bytes"].as_u64().unwrap() > 0,
        "{applied}"
    );
    let status = archmeld_core::storage::storage_status(&fixture.store).unwrap();
    assert!(status["recent_storage_runs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|run| run["kind"] == "gc"), "{status}");
}

#[test]
fn storage_prune_expires_audit_index_jobs_idempotency_and_events() {
    let mut fixture = common::setup("d3-prune");
    let project = fixture.project.clone();
    let snapshot = fixture
        .store
        .latest_snapshot_id(&project)
        .unwrap()
        .expect("fixture snapshot");
    fixture
        .store
        .record_access("principal.test", "tester", "GET", "/v1/status", Some(&project), 200, 1)
        .unwrap();
    fixture
        .store
        .record_access("principal.test", "tester", "GET", "/v1/status", Some(&project), 200, 1)
        .unwrap();
    fixture
        .store
        .insert_index_run(&json!({
            "project_id": project,
            "snapshot_id": snapshot,
            "run_id": "run.index.old",
            "cli_commit": "old",
        }))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1_100));
    fixture
        .store
        .insert_index_run(&json!({
            "project_id": project,
            "snapshot_id": snapshot,
            "run_id": "run.index.latest",
            "cli_commit": "latest",
        }))
        .unwrap();
    let job = archmeld_core::jobs::create_job(&mut fixture.store, &project, "index").unwrap();
    let job_id = job["id"].as_str().unwrap().to_string();
    archmeld_core::jobs::transition_job(
        &mut fixture.store,
        &project,
        &job_id,
        "failed",
        1.0,
    )
    .unwrap();
    fixture
        .store
        .idempotency_put(&project, "index", "key.d3", "digest", 200, &json!({"ok": true}))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1_100));

    let request = json!({
        "project_id": project,
        "snapshots_keep": 1,
        "index_runs_days": 0,
        "audit_days": 0,
        "jobs_days": 0,
        "idempotency_days": 0,
        "events_before_sequence": 2,
    });
    let dry = archmeld_core::storage::prune_storage(&mut fixture.store, &request, true).unwrap();
    assert_eq!(dry["categories"]["snapshots"]["candidate_count"], 0, "{dry}");
    assert_eq!(dry["categories"]["access_audit"]["candidate_count"], 2, "{dry}");
    assert_eq!(dry["categories"]["jobs"]["candidate_count"], 1, "{dry}");
    assert!(
        dry["categories"]["idempotency"]["candidate_count"]
            .as_u64()
            .unwrap()
            >= 1,
        "{dry}"
    );
    assert_eq!(dry["categories"]["events"]["candidate_count"], 2, "{dry}");
    assert_eq!(dry["categories"]["index_runs"]["candidate_count"], 1, "{dry}");

    let applied =
        archmeld_core::storage::prune_storage(&mut fixture.store, &request, false).unwrap();
    assert!(applied["storage_run_id"].as_str().is_some(), "{applied}");
    assert_eq!(applied["categories"]["access_audit"]["deleted_count"], 2, "{applied}");
    assert_eq!(applied["categories"]["jobs"]["deleted_count"], 1, "{applied}");
    assert!(
        applied["categories"]["idempotency"]["deleted_count"]
            .as_u64()
            .unwrap()
            >= 1,
        "{applied}"
    );
    assert_eq!(applied["categories"]["events"]["deleted_count"], 2, "{applied}");
    assert_eq!(applied["categories"]["index_runs"]["deleted_count"], 1, "{applied}");

    let audit = fixture.store.list_access_audit(0, 100).unwrap();
    assert_eq!(audit["count"], 0, "{audit}");
    assert_eq!(audit["resync_required"], true, "{audit}");
    assert!(audit["oldest_sequence"].as_i64().unwrap() > 0, "{audit}");
    let export = applied["categories"]["access_audit"]["export_path"]
        .as_str()
        .expect("audit export");
    assert!(Path::new(export).is_file(), "audit export {export} must exist");
    assert!(
        Path::new(&format!("{export}.sha256")).is_file(),
        "audit export digest sidecar must exist"
    );
    assert!(fixture.store.job_count(&project).unwrap() == 0);
    assert!(fixture
        .store
        .idempotency_get(&project, "index", "key.d3")
        .unwrap()
        .is_none());
    assert_eq!(
        fixture
            .store
            .latest_index_run(&project, &snapshot)
            .unwrap()
            .unwrap()["cli_commit"],
        "latest"
    );
    let page = archmeld_core::events::events_after(&fixture.store, &project, Some(0)).unwrap();
    assert!(page.resync_required, "old event cursor must request a resync");
    let status = archmeld_core::storage::storage_status(&fixture.store).unwrap();
    for component in [
        "state_db",
        "objects",
        "index_graph",
        "codegraph",
        "staging",
        "verify_sandboxes",
        "scenario_sandboxes",
        "backups",
    ] {
        assert!(
            status["component_bytes"][component].is_u64(),
            "storage status must account {component}: {status}"
        );
    }
}

#[test]
fn storage_prune_can_clear_rebuildable_index_caches() {
    let mut fixture = common::setup("p1-clear-index-cache");
    let state = fixture.store.root().to_path_buf();
    fs::create_dir_all(state.join("index-graph").join("chunk")).unwrap();
    fs::write(state.join("index-graph").join("chunk").join("cache.bin"), vec![7u8; 1024]).unwrap();
    fs::create_dir_all(state.join("codegraph").join("projects").join("p")).unwrap();
    fs::write(
        state.join("codegraph").join("projects").join("p").join("index_state.json"),
        b"{\"state\":true}",
    )
    .unwrap();
    let request = json!({
        "project_id": fixture.project,
        "clear_index_cache": true,
    });
    let dry = archmeld_core::storage::prune_storage(&mut fixture.store, &request, true).unwrap();
    assert_eq!(dry["categories"]["index_cache"]["candidate_count"], 2, "{dry}");
    assert_eq!(dry["categories"]["index_cache"]["bytes_freed"], 0, "{dry}");
    assert!(state.join("index-graph").exists());
    assert!(state.join("codegraph").exists());

    let applied =
        archmeld_core::storage::prune_storage(&mut fixture.store, &request, false).unwrap();
    assert_eq!(applied["categories"]["index_cache"]["deleted_count"], 2, "{applied}");
    assert_eq!(
        applied["categories"]["index_cache"]["bytes_freed"],
        1024 + 14,
        "{applied}"
    );
    assert!(!state.join("index-graph").exists());
    assert!(!state.join("codegraph").exists());
    assert!(fixture.store.integrity_check().unwrap().is_empty());
}

#[test]
fn default_retention_is_automatic_and_keeps_newest_ten() {
    let mut fixture = common::setup("default-retention");
    let initial = fixture.snapshot_id.clone();
    let status = retention_status(&fixture.store, &fixture.project).unwrap();
    assert_eq!(status["configured"], false);
    assert_eq!(status["policy_source"], "default");
    assert_eq!(status["effective_keep_snapshots"], 10);
    assert_eq!(status["effective_auto_prune"], true);

    let mut snapshots = Vec::new();
    let mut last_retention = None;
    for index in 0..11 {
        let (snapshot, retention) =
            capture_after_change(&mut fixture, &format!("VALUE = {}
", 100 + index));
        snapshots.push(snapshot);
        last_retention = retention;
    }
    let last_retention = last_retention.expect("default automatic pruning returns a result");
    assert_eq!(last_retention["mode"], "automatic", "{last_retention}");
    assert!(last_retention["deleted_count"].as_u64().unwrap() >= 1, "{last_retention}");
    let newest_ten = &snapshots[1..];
    for snapshot in &snapshots[1..] {
        assert!(
            fixture.store.snapshot_payload(&fixture.project, snapshot).unwrap().is_some(),
            "{snapshot} should be within the default keep window"
        );
    }
    assert!(
        fixture.store.snapshot_payload(&fixture.project, &snapshots[0]).unwrap().is_none(),
        "oldest unreferenced snapshot should be pruned automatically"
    );
    assert!(
        fixture.store.snapshot_payload(&fixture.project, &initial).unwrap().is_some(),
        "the architecture-referenced initial snapshot must be retained"
    );
    assert_eq!(newest_ten.len(), 10);
    let runs = list_retention_runs(&fixture.store, &fixture.project).unwrap();
    assert!(
        runs.iter().any(|run| run["mode"] == "automatic" && run["deleted_count"] == 1),
        "automatic default retention must be recorded: {runs:?}"
    );
    assert!(fixture.store.integrity_check().unwrap().is_empty());
}

#[test]
fn storage_status_reports_blob_accounting_and_disk_headroom() {
    let fixture = common::setup("storage-accounting");
    let state = fixture.store.root().to_path_buf();
    let before = archmeld_core::storage::storage_status(&fixture.store).unwrap();
    let hex = format!("ab{}", "cd".repeat(31));
    let orphan_path = state.join("objects").join("sha256").join(&hex[..2]).join(&hex[2..]);
    fs::create_dir_all(orphan_path.parent().unwrap()).unwrap();
    fs::write(&orphan_path, vec![7u8; 1024]).unwrap();
    let status = archmeld_core::storage::storage_status(&fixture.store).unwrap();
    assert!(status["status"].as_str().is_some(), "{status}");
    assert!(status["warnings"].is_array(), "{status}");
    assert!(status["disk_free_bytes"].as_u64().is_some(), "{status}");
    assert!(status["disk_total_bytes"].as_u64().is_some(), "{status}");
    let accounting = &status["blob_accounting"];
    assert!(accounting["artifact_rows"].as_u64().unwrap() >= 1, "{accounting}");
    assert_eq!(
        accounting["unreferenced_objects"].as_u64().unwrap(),
        before["blob_accounting"]["unreferenced_objects"].as_u64().unwrap() + 1,
        "{accounting}"
    );
    assert_eq!(
        accounting["unreferenced_bytes"].as_u64().unwrap(),
        before["blob_accounting"]["unreferenced_bytes"].as_u64().unwrap() + 1024,
        "{accounting}"
    );
    assert_eq!(
        accounting["orphan_files"].as_u64().unwrap(),
        before["blob_accounting"]["orphan_files"].as_u64().unwrap() + 1,
        "{accounting}"
    );
    assert_eq!(
        accounting["orphan_bytes"].as_u64().unwrap(),
        before["blob_accounting"]["orphan_bytes"].as_u64().unwrap() + 1024,
        "{accounting}"
    );
    assert!(accounting["shared_references"]["file_blobs"]["saved_bytes"].is_u64());
    assert!(accounting["shared_references"]["evidence_artifacts"]["saved_bytes"].is_u64());
    assert!(status["component_bytes"]["objects"].as_u64().unwrap() >= status["cas_bytes"].as_u64().unwrap());
}

