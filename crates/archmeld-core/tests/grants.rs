// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Stored execution grants: binding, idempotency, expiry and revocation.

use archmeld_core::grants::{
    check_grant, issue_grant, issue_grant_with_policy, list_grants, revoke_grant,
};
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::{now_unix, Store, VerificationRunStart};
use serde_json::json;
use std::fs;

const SNAPSHOT: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("state")).unwrap();
    store.ensure_project("project.grant", "expedition").unwrap();
    (dir, store)
}

#[test]
fn grants_are_bound_checked_and_idempotent() {
    let (_dir, mut store) = store();
    let request = json!({
        "project_id": "project.grant",
        "kind": "scenario",
        "workspace_handle": "ws.grant",
        "snapshot_id": SNAPSHOT,
        "reason": "run the scenario fixture",
        "idempotency_key": "grant-request-1",
        "grant_id": "grant.test.one",
    });
    let issued = issue_grant(&mut store, &request, "cli.test").unwrap();
    assert_eq!(issued["grant_id"], "grant.test.one");
    assert_eq!(issued["issued_by"], "cli.test");
    assert_eq!(issued["kind"], "scenario");

    let again = issue_grant(&mut store, &request, "cli.test").unwrap();
    assert_eq!(again, issued, "the same idempotency key returns the grant");

    assert!(check_grant(
        &store,
        "project.grant",
        "grant.test.one",
        "scenario",
        "ws.grant",
        Some(SNAPSHOT)
    )
    .is_ok());
    assert!(check_grant(
        &store,
        "project.grant",
        "grant.test.one",
        "verification",
        "ws.grant",
        Some(SNAPSHOT)
    )
    .is_err());
    assert!(check_grant(
        &store,
        "project.grant",
        "grant.test.one",
        "scenario",
        "ws.other",
        Some(SNAPSHOT)
    )
    .is_err());
    assert!(check_grant(
        &store,
        "project.grant",
        "grant.test.one",
        "scenario",
        "ws.grant",
        Some("sha256:2222222222222222222222222222222222222222222222222222222222222222")
    )
    .is_err());
    assert!(check_grant(
        &store,
        "project.grant",
        "grant.missing",
        "scenario",
        "ws.grant",
        None
    )
    .is_err());

    let listed = list_grants(&store, Some("project.grant"), 10).unwrap();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["grants"][0]["grant_id"], "grant.test.one");

    let revoked = revoke_grant(&mut store, "project.grant", "grant.test.one", "cli.test").unwrap();
    assert_eq!(revoked["state"], "revoked");
    assert_eq!(revoked["changed"], true);
    assert!(check_grant(
        &store,
        "project.grant",
        "grant.test.one",
        "scenario",
        "ws.grant",
        Some(SNAPSHOT)
    )
    .is_err());
    let again = revoke_grant(&mut store, "project.grant", "grant.test.one", "cli.test").unwrap();
    assert_eq!(again["changed"], false, "revocation is idempotent");
}

#[test]
fn an_expired_grant_is_rejected_at_check_time() {
    let (_dir, mut store) = store();
    let expires_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 1;
    issue_grant(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "verification",
            "workspace_handle": "ws.grant",
            "reason": "short lived",
            "expires_at": expires_at,
            "idempotency_key": "grant-request-expiry",
            "grant_id": "grant.test.expiry",
        }),
        "cli.test",
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let error = check_grant(
        &store,
        "project.grant",
        "grant.test.expiry",
        "verification",
        "ws.grant",
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("expired"), "{error}");
}

#[test]
fn a_grant_cannot_change_kind_under_the_same_id() {
    let (_dir, mut store) = store();
    issue_grant(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "first",
            "idempotency_key": "grant-request-kind",
            "grant_id": "grant.test.kind",
        }),
        "cli.test",
    )
    .unwrap();
    let error = issue_grant(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "verification",
            "workspace_handle": "ws.grant",
            "reason": "second",
            "idempotency_key": "grant-request-kind-2",
            "grant_id": "grant.test.kind",
        }),
        "cli.test",
    )
    .unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error}");
}

#[test]
fn grant_ttl_policy_defaults_limits_admin_override_and_renewal() {
    let (_dir, mut store) = store();
    let now = now_unix();
    let default_grant = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "default ttl",
            "idempotency_key": "ttl-default",
            "grant_id": "grant.ttl.default",
        }),
        "ops",
        false,
    )
    .unwrap();
    assert_eq!(default_grant["expires_source"], "default");
    assert_eq!(default_grant["state"], "active");
    let default_expiry = default_grant["expires_at"].as_i64().unwrap();
    assert!(
        (default_expiry - (now + 3600)).abs() <= 5,
        "scenario default TTL should be one hour, got {default_expiry} vs {}",
        now + 3600
    );

    let explicit = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "explicit ttl",
            "expires_in_seconds": 90,
            "idempotency_key": "ttl-explicit",
            "grant_id": "grant.ttl.explicit",
        }),
        "ops",
        false,
    )
    .unwrap();
    assert_eq!(explicit["expires_source"], "explicit");
    let explicit_expiry = explicit["expires_at"].as_i64().unwrap();
    assert!(
        (explicit_expiry - (now + 90)).abs() <= 5,
        "explicit expiry mismatch: {explicit_expiry}"
    );

    let conflict = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "both expiry forms",
            "expires_at": now + 600,
            "expires_in_seconds": 600,
            "idempotency_key": "ttl-both",
        }),
        "ops",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(conflict.contains("cannot both be provided"), "{conflict}");

    let past = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "past expiry",
            "expires_at": now - 10,
            "idempotency_key": "ttl-past",
        }),
        "ops",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(past.contains("in the past"), "{past}");

    let over_limit = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "beyond scenario maximum",
            "expires_in_seconds": 8 * 24 * 3600,
            "idempotency_key": "ttl-scenario-over",
        }),
        "approver",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(over_limit.contains("grant_ttl_exceeded"), "{over_limit}");

    let verification_over = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "verification",
            "workspace_handle": "ws.grant",
            "reason": "beyond verification maximum",
            "expires_in_seconds": 31 * 24 * 3600,
            "idempotency_key": "ttl-verification-over",
        }),
        "approver",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(verification_over.contains("grant_ttl_exceeded"), "{verification_over}");

    let non_admin_no_expiry = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "no expiry non-admin",
            "no_expiry": true,
            "idempotency_key": "ttl-noexpiry-denied",
        }),
        "approver",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(non_admin_no_expiry.contains("grant_policy"), "{non_admin_no_expiry}");

    let admin_no_expiry = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "admin no expiry",
            "no_expiry": true,
            "idempotency_key": "ttl-noexpiry-admin",
            "grant_id": "grant.ttl.noexpiry",
        }),
        "admin",
        true,
    )
    .unwrap();
    assert!(admin_no_expiry["expires_at"].is_null());
    assert_eq!(admin_no_expiry["expires_source"], "admin_no_expiry");
    assert!(admin_no_expiry["policy_exception"]
        .as_str()
        .unwrap()
        .contains("admin"));
    assert_eq!(admin_no_expiry["state"], "active");

    let admin_over = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "verification",
            "workspace_handle": "ws.grant",
            "reason": "admin extension",
            "expires_in_seconds": 31 * 24 * 3600,
            "idempotency_key": "ttl-admin-over",
            "grant_id": "grant.ttl.over",
        }),
        "admin",
        true,
    )
    .unwrap();
    assert_eq!(admin_over["expires_source"], "admin_override");
    assert!(admin_over["policy_exception"]
        .as_str()
        .unwrap()
        .contains("maximum"));
    assert!(admin_over["expires_at"].as_i64().is_some());

    let renewed = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "reason": "renewed grant",
            "renewed_from": "grant.ttl.default",
            "idempotency_key": "ttl-renewed",
            "grant_id": "grant.ttl.renewed",
        }),
        "ops",
        false,
    )
    .unwrap();
    assert_eq!(renewed["renewed_from"], "grant.ttl.default");
    let old = store
        .execution_grant("project.grant", "grant.ttl.default")
        .unwrap()
        .unwrap();
    assert_eq!(old.expires_at, Some(default_expiry), "old grant stays immutable");
    let bad_renewal = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant",
            "kind": "scenario",
            "workspace_handle": "ws.other",
            "reason": "wrong scope renewal",
            "renewed_from": "grant.ttl.default",
            "idempotency_key": "ttl-renewed-bad",
        }),
        "ops",
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(bad_renewal.contains("renewal must keep"), "{bad_renewal}");

    let listed = list_grants(&store, Some("project.grant"), 50).unwrap();
    assert!(listed["grants"]
        .as_array()
        .unwrap()
        .iter()
        .any(|grant| grant["grant_id"] == "grant.ttl.noexpiry"
            && grant["expires_source"] == "admin_no_expiry"));
}

#[test]
fn revocation_marks_active_runs_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.py"), "x = 1\n").unwrap();
    let mut store = Store::open(dir.path().join("state")).unwrap();
    store.ensure_project("project.grant.run", "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        "project.grant.run",
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "grant-run"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let config = snapshot.snapshot["config_digest"].as_str().unwrap().to_string();
    let scenario_grant = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant.run",
            "kind": "scenario",
            "workspace_handle": "ws.grant",
            "snapshot_id": snapshot.snapshot_id,
            "reason": "active scenario",
            "idempotency_key": "active-scenario-grant",
            "grant_id": "grant.run.scenario",
        }),
        "ops",
        false,
    )
    .unwrap();
    assert!(scenario_grant["expires_at"].as_i64().is_some());
    let now = now_unix();
    store
        .start_scenario_run(
            "project.grant.run",
            "run.active",
            &snapshot.snapshot_id,
            &config,
            "grant.run.scenario",
            now,
        )
        .unwrap();
    assert!(!store
        .run_cancel_requested("project.grant.run", "scenario", "run.active")
        .unwrap());
    let revoked = revoke_grant(
        &mut store,
        "project.grant.run",
        "grant.run.scenario",
        "ops",
    )
    .unwrap();
    assert_eq!(revoked["changed"], true);
    assert_eq!(revoked["cancelled_count"], 1);
    let affected = revoked["affected_runs"].as_array().unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0]["kind"], "scenario");
    assert_eq!(affected[0]["run_id"], "run.active");
    assert_eq!(affected[0]["state"], "cancel_requested");
    assert!(store
        .run_cancel_requested("project.grant.run", "scenario", "run.active")
        .unwrap());
    let second = revoke_grant(
        &mut store,
        "project.grant.run",
        "grant.run.scenario",
        "ops",
    )
    .unwrap();
    assert_eq!(second["changed"], false);
    assert_eq!(second["cancelled_count"], 0);
    assert!(second["affected_runs"].as_array().unwrap().is_empty());

    let verification_grant = issue_grant_with_policy(
        &mut store,
        &json!({
            "project_id": "project.grant.run",
            "kind": "verification",
            "workspace_handle": "ws.grant",
            "reason": "active verification",
            "idempotency_key": "active-verification-grant",
            "grant_id": "grant.run.verification",
        }),
        "ops",
        false,
    )
    .unwrap();
    assert!(verification_grant["expires_at"].as_i64().is_some());
    store
        .start_verification_run(&VerificationRunStart {
            project_id: "project.grant.run",
            verification_id: "verification.active",
            changeset_id: "changeset.active",
            changeset_revision: 1,
            snapshot_id: &snapshot.snapshot_id,
            base_snapshot_id: &snapshot.snapshot_id,
            contract_id: "contract.active",
            contract_digest: "sha256:contract",
            toolchain_digest: "sha256:toolchain",
            environment_json: "{}",
            started_at: now,
            grant_id: "grant.run.verification",
        })
        .unwrap();
    let revoked = revoke_grant(
        &mut store,
        "project.grant.run",
        "grant.run.verification",
        "ops",
    )
    .unwrap();
    assert_eq!(revoked["cancelled_count"], 1);
    let affected = revoked["affected_runs"].as_array().unwrap();
    assert_eq!(affected[0]["kind"], "verification");
    assert_eq!(affected[0]["run_id"], "verification.active");
    assert!(store
        .run_cancel_requested("project.grant.run", "verification", "verification.active")
        .unwrap());

    store
        .start_scenario_run(
            "project.grant.run",
            "run.manual",
            &snapshot.snapshot_id,
            &config,
            "grant.manual",
            now,
        )
        .unwrap();
    assert!(store
        .cancel_scenario_run("project.grant.run", "run.manual", now)
        .unwrap());
    assert!(store
        .cancel_scenario_run("project.grant.run", "run.manual", now + 1)
        .unwrap());
    assert!(!store
        .cancel_scenario_run("project.grant.run", "run.missing", now)
        .unwrap());
    assert!(store
        .run_cancel_requested("project.grant.run", "scenario", "run.manual")
        .unwrap());
}
