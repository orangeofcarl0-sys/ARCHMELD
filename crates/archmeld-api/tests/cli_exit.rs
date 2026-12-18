// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Process-level checks for the explicit CI exit contract. Only commands that
//! need no index helper are exercised here; the state mapping itself is unit
//! tested in `cli.rs`.

use archmeld_core::store::Store;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

fn run(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_archmeld"))
        .args(arguments)
        .output()
        .expect("archmeld CLI runs")
}

fn text(path: &Path) -> &str {
    path.to_str().expect("utf-8 test path")
}

#[test]
fn map_check_exit_code_separates_absent_from_ok() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let state = dir.path().join("state");
    let base = vec![
        "map",
        "check",
        "--state",
        text(&state),
        "--project",
        "project.exit",
        "--workspace",
        text(&root),
    ];
    let mut with_flag = base.clone();
    with_flag.push("--exit-code");
    let output = run(&with_flag);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["state"], "absent");

    let output = run(&base);
    assert_eq!(
        output.status.code(),
        Some(0),
        "without --exit-code an absent map is still a successful check"
    );
}

#[test]
fn a_failed_check_exits_two_but_a_normal_failure_still_exits_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let missing = dir.path().join("missing-repo");
    let output = run(&[
        "map",
        "check",
        "--state",
        text(&state),
        "--project",
        "project.exit",
        "--workspace",
        text(&missing),
        "--exit-code",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error"));

    let output = run(&[
        "map",
        "check",
        "--state",
        text(&state),
        "--project",
        "project.exit",
        "--workspace",
        text(&missing),
    ]);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn status_unknown_freshness_is_not_stale() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let state = dir.path().join("state");
    let output = run(&[
        "status",
        "--state",
        text(&state),
        "--workspace",
        text(&root),
        "--fail-on-stale",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn review_diff_reports_two_when_the_check_cannot_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let state = dir.path().join("state");
    let output = run(&[
        "review-diff",
        "--state",
        text(&state),
        "--project",
        "project.exit",
        "--workspace",
        text(&root),
        "--exit-code",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no snapshot"));
}

#[test]
fn help_advertises_the_groups_and_the_check_contract() {
    let output = run(&["--help"]);
    assert_eq!(output.status.code(), Some(0));
    let help = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "Read-only:",
        "Ledger writes:",
        "Workspace writes:",
        "Secrets:",
        "EXIT CODES",
        "2 = the check could not run",
    ] {
        assert!(help.contains(expected), "missing {expected} in:\n{help}");
    }
    for command in ["status", "review-diff", "map", "backup"] {
        assert!(
            help.contains(command),
            "missing command {command} in:\n{help}"
        );
    }
}

#[test]
fn storage_gc_dry_run_apply_and_maintenance_lock_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let orphan = {
        let mut store = Store::open(&state).unwrap();
        store.put_blob(b"orphan-for-storage-gc", "text/plain").unwrap()
    };
    let dry = run(&[
        "storage",
        "gc",
        "--state",
        text(&state),
        "--older-than-hours",
        "0",
    ]);
    assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["dry_run"], true, "{value}");
    assert!(value["candidate_count"].as_u64().unwrap() >= 1, "{value}");
    assert_eq!(value["deleted_count"], 0, "{value}");
    {
        let store = Store::open(&state).unwrap();
        assert!(store.blob_exists(&orphan).unwrap());
    }

    let applied = run(&[
        "storage",
        "gc",
        "--state",
        text(&state),
        "--older-than-hours",
        "0",
        "--apply",
    ]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    let value: Value = serde_json::from_slice(&applied.stdout).unwrap();
    assert_eq!(value["dry_run"], false, "{value}");
    assert!(value["deleted_count"].as_u64().unwrap() >= 1, "{value}");
    assert!(value["run_id"].as_str().is_some(), "{value}");
    {
        let store = Store::open(&state).unwrap();
        assert!(!store.blob_exists(&orphan).unwrap());
    }

    let locked_blob = {
        let mut store = Store::open(&state).unwrap();
        store.put_blob(b"locked-orphan", "text/plain").unwrap()
    };
    std::fs::write(
        state.join(".maintenance.lock"),
        "pid=999999\ncreated_at=0\n",
    )
    .unwrap();
    let locked = run(&[
        "storage",
        "gc",
        "--state",
        text(&state),
        "--older-than-hours",
        "0",
        "--apply",
    ]);
    assert_eq!(locked.status.code(), Some(1), "{:?}", locked.status);
    assert!(
        String::from_utf8_lossy(&locked.stderr).contains("maintenance lock"),
        "{}",
        String::from_utf8_lossy(&locked.stderr)
    );
    {
        let store = Store::open(&state).unwrap();
        assert!(store.blob_exists(&locked_blob).unwrap());
    }
    std::fs::remove_file(state.join(".maintenance.lock")).unwrap();
}

#[test]
fn storage_prune_is_a_dry_run_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    {
        let mut store = Store::open(&state).unwrap();
        store.ensure_project("project.cli.prune", "expedition").unwrap();
    }
    let output = run(&[
        "storage",
        "prune",
        "--state",
        text(&state),
        "--project",
        "project.cli.prune",
        "--snapshots-keep",
        "1",
        "--clear-index-cache",
        "--audit-days",
        "0",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["dry_run"], true, "{value}");
    assert_eq!(
        value["categories"]["snapshots"]["snapshot_count"], 0, "{value}"
    );
    assert_eq!(
        value["categories"]["index_cache"]["candidate_count"], 0, "{value}"
    );
    assert_eq!(value["categories"]["access_audit"]["deleted_count"], 0, "{value}");
    assert_eq!(value["storage_run_id"], Value::Null, "{value}");
}

#[test]
fn storage_retention_reports_defaults_and_applies_a_policy() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    {
        let mut store = Store::open(&state).unwrap();
        store.ensure_project("project.cli.retention", "expedition").unwrap();
    }
    let report = run(&[
        "storage",
        "retention",
        "--state",
        text(&state),
        "--project",
        "project.cli.retention",
    ]);
    assert!(report.status.success(), "{}", String::from_utf8_lossy(&report.stderr));
    let value: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(value["configured"], false, "{value}");
    assert_eq!(value["policy_source"], "default", "{value}");
    assert_eq!(value["effective_keep_snapshots"], 10, "{value}");
    assert_eq!(value["effective_auto_prune"], true, "{value}");

    let dry = run(&[
        "storage",
        "retention",
        "--state",
        text(&state),
        "--project",
        "project.cli.retention",
        "--keep-snapshots",
        "3",
        "--auto-prune",
        "false",
    ]);
    assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["dry_run"], true, "{value}");
    assert_eq!(value["keep_snapshots"], 3, "{value}");
    assert_eq!(value["auto_prune"], false, "{value}");
    assert_eq!(value["current"]["configured"], false, "{value}");

    let apply = run(&[
        "storage",
        "retention",
        "--state",
        text(&state),
        "--project",
        "project.cli.retention",
        "--keep-snapshots",
        "3",
        "--auto-prune",
        "false",
        "--apply",
    ]);
    assert!(apply.status.success(), "{}", String::from_utf8_lossy(&apply.stderr));
    let value: Value = serde_json::from_slice(&apply.stdout).unwrap();
    assert_eq!(value["configured"], true, "{value}");
    assert_eq!(value["keep_snapshots"], 3, "{value}");
    assert_eq!(value["auto_prune"], false, "{value}");
    assert_eq!(value["effective_keep_snapshots"], 3, "{value}");
    assert_eq!(value["effective_auto_prune"], false, "{value}");
}
#[test]
fn storage_policy_and_maintain_apply_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let copy_path = state.join("scenario-sandboxes").join("expired-copy");
    {
        let mut store = Store::open(&state).unwrap();
        store.ensure_project("project.cli.policy", "expedition").unwrap();
        std::fs::create_dir_all(&copy_path).unwrap();
        std::fs::write(copy_path.join("a.txt"), b"copy").unwrap();
        store
            .register_working_copy(&archmeld_core::store::WorkingCopySpec {
                kind: "scenario_sandbox",
                project_id: Some("project.cli.policy"),
                owner_type: "working_copy",
                owner_id: "expired",
                path: &copy_path,
                expires_at: Some(archmeld_core::store::now_unix() - 60),
                reason: Some("expired test copy"),
            })
            .unwrap();
    }
    let policy = run(&[
        "storage",
        "policy",
        "--state",
        text(&state),
        "--set",
        "working_copy_ttl_days=3",
        "--set",
        "helper_cache_max_bytes=1024",
    ]);
    assert!(policy.status.success(), "{}", String::from_utf8_lossy(&policy.stderr));
    let value: Value = serde_json::from_slice(&policy.stdout).unwrap();
    assert_eq!(value["dry_run"], true, "{value}");
    assert_eq!(value["proposed"]["working_copy_ttl_days"], 3, "{value}");
    let applied = run(&[
        "storage",
        "policy",
        "--state",
        text(&state),
        "--set",
        "working_copy_ttl_days=3",
        "--set",
        "helper_cache_max_bytes=1024",
        "--apply",
    ]);
    assert!(applied.status.success(), "{}", String::from_utf8_lossy(&applied.stderr));
    let value: Value = serde_json::from_slice(&applied.stdout).unwrap();
    assert_eq!(value["effective"]["working_copy_ttl_days"], 3, "{value}");
    let report = run(&["storage", "status", "--state", text(&state)]);
    assert!(report.status.success());
    let value: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(value["working_copies"]["count"], 1, "{value}");
    assert!(value["graph_chunk_cache"]["max_bytes"].as_u64().is_some(), "{value}");

    let dry = run(&[
        "storage",
        "maintain",
        "--state",
        text(&state),
        "--project",
        "project.cli.policy",
        "--older-than-hours",
        "0",
    ]);
    assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["dry_run"], true, "{value}");
    assert_eq!(value["categories"]["working_copies"]["candidate_count"], 1, "{value}");
    assert!(copy_path.exists());
    let applied = run(&[
        "storage",
        "maintain",
        "--state",
        text(&state),
        "--project",
        "project.cli.policy",
        "--older-than-hours",
        "0",
        "--apply",
    ]);
    assert!(applied.status.success(), "{}", String::from_utf8_lossy(&applied.stderr));
    let value: Value = serde_json::from_slice(&applied.stdout).unwrap();
    assert_eq!(value["categories"]["working_copies"]["deleted_count"], 1, "{value}");
    assert!(!copy_path.exists());
    assert!(value["storage_run_id"].is_string(), "{value}");
}

#[test]
fn cli_grant_issue_applies_ttl_policy_and_admin_override() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let state = dir.path().join("state");
    let issue = |extra: &[&str]| -> Output {
        let mut args = vec![
            "grant",
            "issue",
            "--state",
            text(&state),
            "--project",
            "project.cli.grant",
            "--kind",
            "scenario",
            "--workspace",
            text(&root),
            "--reason",
            "cli ttl test",
        ];
        args.extend_from_slice(extra);
        run(&args)
    };
    let output = issue(&["--expires-in", "90", "--grant-id", "grant.cli.default"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["expires_source"], "explicit", "{value}");
    assert!(value["expires_at"].as_i64().is_some(), "{value}");

    let output = issue(&[
        "--expires-in",
        "8d",
        "--grant-id",
        "grant.cli.over",
        "--idempotency-key",
        "cli-over",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("grant_ttl_exceeded"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = issue(&[
        "--no-expiry",
        "--grant-id",
        "grant.cli.noexpiry",
        "--idempotency-key",
        "cli-noexpiry-denied",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("grant_policy"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = issue(&[
        "--no-expiry",
        "--admin-override",
        "--grant-id",
        "grant.cli.noexpiry",
        "--idempotency-key",
        "cli-noexpiry-admin",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["expires_source"], "admin_no_expiry", "{value}");
    assert!(value["expires_at"].is_null(), "{value}");

    let output = issue(&[
        "--renew-of",
        "grant.cli.default",
        "--admin-override",
        "--grant-id",
        "grant.cli.renewed",
        "--idempotency-key",
        "cli-renewed",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["renewed_from"], "grant.cli.default", "{value}");
}
