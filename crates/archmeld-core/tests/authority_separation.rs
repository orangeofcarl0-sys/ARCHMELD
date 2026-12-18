// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! ADR-074: the approver and the executor are distinct principals when the
//! server enforces separation of duties.

mod common;

use serde_json::{json, Value};

fn prepared_change(fixture: &mut common::Fixture) -> Value {
    common::approved_plan(fixture, "plan.separation", &["src/a.py"]);
    common::create_changeset(fixture, "cs.separation", "plan.separation", &[]);
    let seeded = common::prepare(fixture, "cs.separation", 1, None, "seed").unwrap();
    let staging = common::staging_path(fixture, &seeded);
    common::write_file(&staging, "src/a.py", "VALUE = 2\n");
    let transform = common::transform(fixture, "manual_edit", json!([]));
    common::prepare(
        fixture,
        "cs.separation",
        seeded["revision"].as_i64().unwrap(),
        Some(transform),
        "transform",
    )
    .unwrap()
}

#[test]
fn apply_rejects_the_approving_principal_and_accepts_another() {
    let mut fixture = common::setup("authority-separation");
    let prepared = prepared_change(&mut fixture);
    let revision = prepared["revision"].as_i64().unwrap();
    let digest = prepared["prepared_digest"]
        .as_str()
        .unwrap()
        .to_string();
    let approval = archmeld_core::changeset::approve_prepared_change_with(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "changeset_id": "cs.separation",
            "expected_revision": revision,
            "prepared_digest": digest,
            "actor": "<identity>",
            "idempotency_key": "approve-separation",
        }),
        Some("pr.approver"),
    )
    .unwrap();
    assert_eq!(approval["approval"]["principal_id"], "pr.approver");
    let approval_id = approval["approval"]["approval_id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut apply = |fixture: &mut common::Fixture, principal: &str| {
        archmeld_core::apply::apply_changeset_authorized(
            &mut fixture.store,
            &json!({
                "project_id": fixture.project,
                "changeset_id": "cs.separation",
                "expected_revision": revision,
                "prepared_digest": digest,
                "approval_id": approval_id,
                "actor": "<identity>",
                "workspace_handle": fixture.handle,
                "idempotency_key": "apply-separation",
            }),
            Some(principal),
            true,
            None,
        )
    };

    let error = apply(&mut fixture, "pr.approver").unwrap_err();
    assert!(
        error.to_string().contains("separation_of_duties"),
        "{error}"
    );

    // A rejected apply records no idempotency result, so the distinct executor
    // can still use the same key.
    let applied = apply(&mut fixture, "pr.executor").unwrap();
    assert_eq!(applied["state"], "applied");
}

#[test]
fn a_single_principal_override_keeps_the_legacy_flow() {
    let mut fixture = common::setup("authority-single-principal");
    let prepared = prepared_change(&mut fixture);
    let revision = prepared["revision"].as_i64().unwrap();
    let digest = prepared["prepared_digest"].as_str().unwrap().to_string();
    let approval = archmeld_core::changeset::approve_prepared_change_with(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "changeset_id": "cs.separation",
            "expected_revision": revision,
            "prepared_digest": digest,
            "actor": "<identity>",
            "idempotency_key": "approve-single",
        }),
        Some("pr.operator"),
    )
    .unwrap();
    let applied = archmeld_core::apply::apply_changeset_authorized(
        &mut fixture.store,
        &json!({
            "project_id": fixture.project,
            "changeset_id": "cs.separation",
            "expected_revision": revision,
            "prepared_digest": digest,
            "approval_id": approval["approval"]["approval_id"],
            "actor": "<identity>",
            "workspace_handle": fixture.handle,
            "idempotency_key": "apply-single",
        }),
        Some("pr.operator"),
        false,
        None,
    )
    .unwrap();
    assert_eq!(applied["state"], "applied");
}
