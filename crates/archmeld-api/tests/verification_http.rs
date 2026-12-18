// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Verification over HTTP: phased execution keeps the ledger lock free while
//! checks run, so grant revocation can cancel an in-flight check.

use archmeld_core::apply::apply_changeset;
use archmeld_core::changeset::{
    approve_prepared_change, create_changeset, get_changeset, prepare_changeset,
    SnapshotCaptureOptions,
};
use archmeld_core::hash;
use archmeld_core::interpret::propose_architecture;
use archmeld_core::manager::{derived_workspace_handle, open_project_for_handle};
use archmeld_core::plan::{approve_plan, propose_contract, propose_plan};
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    endpoint: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(state: &Path, token: &str, workspace: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_archmeld-serve"))
        .arg("--state")
        .arg(state)
        .args(["--port", "0", "--token", token, "--allow-workspace"])
        .arg(workspace)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("announcement");
    let announcement: Value = serde_json::from_str(line.trim()).expect("announcement json");
    Server {
        child,
        endpoint: announcement["endpoint"].as_str().unwrap().to_string(),
    }
}

fn http(server: &Server, method: &str, path: &str, token: &str, body: Option<&Value>) -> (u16, Value) {
    let address = server.endpoint.trim_start_matches("http://");
    let mut stream = TcpStream::connect(address).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let payload = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    let value = serde_json::from_str(&body).unwrap_or_else(|_| json!({"raw": body}));
    (status, value)
}

struct Fixture {
    _dir: tempfile::TempDir,
    state: PathBuf,
    root: PathBuf,
    project: String,
    handle: String,
    changeset_id: String,
    revision: i64,
    grant_id: String,
}

fn python_quote(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn fixture(name: &str, command: &str, timeout_ms: u64, grant_id: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.py"), "VALUE = 1\n").unwrap();
    let state = dir.path().join("state");
    let canonical_root = root.canonicalize().unwrap();
    let handle = derived_workspace_handle(&canonical_root).unwrap();
    let mut store = Store::open(&state).unwrap();
    let project = open_project_for_handle(
        &mut store,
        &handle,
        &canonical_root,
        "expedition",
        &state.join("sessions"),
        json!({"profile": "verify-http", "name": name}),
    )
    .unwrap();
    let project_id = project["id"].as_str().unwrap().to_string();
    let build_config = json!({"variant": name});
    let environment = json!({"os": "test"});
    let snapshot = capture_snapshot(
        &mut store,
        &project_id,
        &canonical_root,
        &SnapshotInputs {
            build_config: build_config.clone(),
            environment: environment.clone(),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let architecture = json!({
        "schema_version": "1.0",
        "id": format!("arch.{name}"),
        "project_id": project_id,
        "snapshot_id": snapshot.snapshot_id,
        "revision": 1,
        "layer": "to_be",
        "status": "candidate",
        "components": [{
            "id": "component.verify",
            "name": "Verify",
            "purpose": "verification target",
            "responsibilities": ["verification"],
            "non_responsibilities": [],
            "member_entity_ids": [],
            "owned_state": [],
            "owned_resources": [],
            "runtime_placement": [],
            "evidence_ids": [],
            "open_questions": [],
        }],
        "dependencies": [],
        "rules": [],
        "claim_ids": [],
    });
    propose_architecture(
        &mut store,
        &json!({
            "project_id": project_id,
            "model": architecture,
            "expected_revision": 1,
            "idempotency_key": format!("arch-{name}"),
        }),
    )
    .unwrap();
    let mut contract = json!({
        "schema_version": "1.0",
        "id": "contract.verify",
        "project_id": project_id,
        "revision": 1,
        "kind": "structural_refactor",
        "invariants": ["behavior stays unchanged"],
        "allowed_changes": ["internal refactor"],
        "known_defects": [],
        "checks": [{
            "id": "check.command",
            "kind": "behavior",
            "required": true,
            "description": "command check",
            "command": {"argv": ["python", "-c", command], "cwd": null, "timeout_ms": timeout_ms},
            "checker_id": null,
            "predicate": {"kind": "exit_code", "expected_codes": [0]},
            "input_artifacts": [],
            "sandbox": {"mode": "workspace", "include": [], "exclude": []},
        }],
        "digest": format!("sha256:{}", "0".repeat(64)),
        "frozen": false,
    });
    let mut preimage = contract.clone();
    preimage.as_object_mut().unwrap().remove("digest");
    preimage.as_object_mut().unwrap().remove("frozen");
    contract["digest"] = json!(hash::digest_value(&preimage).unwrap());
    let contract = propose_contract(
        &mut store,
        &json!({
            "project_id": project_id,
            "contract": contract,
            "expected_revision": 1,
            "idempotency_key": format!("contract-{name}"),
        }),
    )
    .unwrap();
    let plan = json!({
        "schema_version": "1.0",
        "id": format!("plan.{name}"),
        "project_id": project_id,
        "revision": 1,
        "kind": "structural_refactor",
        "objective": "verify a staged refactor",
        "non_goals": [],
        "base_snapshot_id": snapshot.snapshot_id,
        "target_architecture_id": format!("arch.{name}"),
        "contract_id": contract["id"],
        "contract_digest": contract["digest"],
        "steps": [{
            "id": "step.1",
            "title": "verified step",
            "depends_on": [],
            "allowed_paths": ["src/a.py"],
            "required_check_ids": ["check.command"],
            "completion_criteria": ["verification passes"],
        }],
        "risks": [],
        "evidence_ids": [],
        "status": "draft",
    });
    let plan = propose_plan(
        &mut store,
        &json!({
            "project_id": project_id,
            "plan": plan,
            "expected_revision": 1,
            "idempotency_key": format!("plan-{name}"),
        }),
    )
    .unwrap();
    approve_plan(
        &mut store,
        &project_id,
        &format!("plan.{name}"),
        plan["revision"].as_i64().unwrap(),
        contract["digest"].as_str().unwrap(),
        "operator",
        &format!("approve-plan-{name}"),
    )
    .unwrap();
    let toolchain_digest = store
        .put_blob(b"{\"toolchain\":\"archmeld-verify-http\"}", "application/json")
        .unwrap();
    let tool_identity = store
        .put_blob(
            b"{\"tool\":\"verify-http-tool\",\"version\":\"1\"}",
            "application/json",
        )
        .unwrap();
    let changeset_id = format!("changeset.{name}");
    create_changeset(
        &mut store,
        &json!({
            "schema_version": "1.0",
            "project_id": project_id,
            "changeset_id": changeset_id,
            "plan_id": format!("plan.{name}"),
            "plan_revision": 2,
            "step_id": "step.1",
            "read_set": [],
            "build_config": build_config,
            "environment": environment,
            "snapshot_options": serde_json::to_value(SnapshotCaptureOptions {
                include_untracked: true,
                ..Default::default()
            })
            .unwrap(),
            "expected_revision": 1,
            "idempotency_key": format!("create-{name}"),
        }),
    )
    .unwrap();
    let seeded = prepare_changeset(
        &mut store,
        &json!({
            "project_id": project_id,
            "changeset_id": changeset_id,
            "expected_revision": 1,
            "toolchain_digest": toolchain_digest,
            "transform": null,
            "idempotency_key": format!("seed-{name}"),
        }),
    )
    .unwrap();
    let staging = PathBuf::from(seeded["staging"]["path"].as_str().unwrap());
    fs::write(staging.join("src/a.py"), "VALUE = 2\n").unwrap();
    let transform = json!({
        "method": "manual_edit",
        "tool": {
            "name": "verify-http-tool",
            "version": "1.0.0",
            "identity_digest": tool_identity,
        },
        "declared_moves": [],
        "patch_artifact": null,
        "prompt_artifact": null,
        "workspace_edit_operations": 0,
        "notes": ["http fixture"],
    });
    let prepared = prepare_changeset(
        &mut store,
        &json!({
            "project_id": project_id,
            "changeset_id": changeset_id,
            "expected_revision": seeded["revision"].as_i64().unwrap(),
            "toolchain_digest": toolchain_digest,
            "transform": transform,
            "idempotency_key": format!("transform-{name}"),
        }),
    )
    .unwrap();
    let approval = approve_prepared_change(
        &mut store,
        &json!({
            "project_id": project_id,
            "changeset_id": changeset_id,
            "expected_revision": prepared["revision"].as_i64().unwrap(),
            "prepared_digest": prepared["prepared_digest"].as_str().unwrap(),
            "actor": "<identity>",
            "idempotency_key": format!("approve-prepared-{name}"),
        }),
    )
    .unwrap();
    let applied = apply_changeset(
        &mut store,
        &json!({
            "project_id": project_id,
            "changeset_id": changeset_id,
            "expected_revision": prepared["revision"].as_i64().unwrap(),
            "prepared_digest": prepared["prepared_digest"].as_str().unwrap(),
            "approval_id": approval["approval"]["approval_id"].as_str().unwrap(),
            "actor": "<identity>",
            "workspace_handle": handle,
            "idempotency_key": format!("apply-{name}"),
        }),
    )
    .unwrap();
    drop(store);
    Fixture {
        _dir: dir,
        state,
        root: canonical_root,
        project: project_id,
        handle,
        changeset_id,
        revision: applied["revision"].as_i64().unwrap(),
        grant_id: grant_id.to_string(),
    }
}

fn issue_verification_grant(server: &Server, fixture: &Fixture) {
    let grant = json!({
        "project_id": fixture.project,
        "kind": "verification",
        "workspace_handle": fixture.handle,
        "reason": "http verification",
        "idempotency_key": format!("grant-{}", fixture.grant_id),
        "grant_id": fixture.grant_id,
    });
    let (status, body) = http(server, "POST", "/v1/grants", "admin-token", Some(&grant));
    assert_eq!(status, 200, "{body}");
}

fn verify_body(fixture: &Fixture, key: &str) -> Value {
    json!({
        "project_id": fixture.project,
        "changeset_id": fixture.changeset_id,
        "expected_revision": fixture.revision,
        "workspace_handle": fixture.handle,
        "execution_grant": {"grant_id": fixture.grant_id},
        "environment": {"profile": "verify-http"},
        "snapshot_id": null,
        "idempotency_key": key,
    })
}

#[test]
fn verification_http_returns_accepted_for_a_passing_check() {
    let fixture = fixture("verify-pass", "print('ok')", 30_000, "grant.verify.pass");
    let server = start(&fixture.state, "admin-token", &fixture.root);
    issue_verification_grant(&server, &fixture);
    let (status, verification) = http(
        &server,
        "POST",
        &format!("/v1/changesets/{}/verify", fixture.changeset_id),
        "admin-token",
        Some(&verify_body(&fixture, "verify-http-pass")),
    );
    assert_eq!(status, 200, "{verification}");
    assert_eq!(verification["verdict"]["acceptance"], true, "{verification}");
    assert_eq!(verification["checks"][0]["state"], "passed", "{verification}");
    assert_eq!(verification["grant_id"], fixture.grant_id, "{verification}");
    assert_eq!(
        get_changeset_snapshot_state(&fixture),
        "verifying",
        "accepted verification keeps the changeset ready for accept"
    );
}

fn get_changeset_snapshot_state(fixture: &Fixture) -> String {
    let store = Store::open(&fixture.state).unwrap();
    let changeset = get_changeset(&store, &fixture.project, &fixture.changeset_id).unwrap();
    changeset["state"].as_str().unwrap_or("").to_string()
}

#[test]
fn grant_revoke_cancels_running_verification_check() {
    let script = python_quote("import time; time.sleep(30)");
    let fixture = fixture(
        "verify-cancel",
        &script,
        60_000,
        "grant.verify.cancel",
    );
    let server = start(&fixture.state, "admin-token", &fixture.root);
    issue_verification_grant(&server, &fixture);
    let endpoint = server.endpoint.clone();
    let body = verify_body(&fixture, "verify-http-cancel");
    let changeset_path = format!("/v1/changesets/{}/verify", fixture.changeset_id);
    let verification = std::thread::spawn(move || {
        let address = endpoint.trim_start_matches("http://");
        let mut stream = TcpStream::connect(address).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let payload = body.to_string();
        let request = format!(
            "POST {changeset_path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer admin-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        stream.write_all(request.as_bytes()).expect("write");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read");
        let status = response
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, body)| body.to_string())
            .unwrap_or_default();
        (status, serde_json::from_str::<Value>(&body).unwrap_or(Value::Null))
    });
    std::thread::sleep(Duration::from_millis(900));
    let started = std::time::Instant::now();
    let (status, revoked) = http(
        &server,
        "POST",
        &format!("/v1/grants/{}/revoke", fixture.grant_id),
        "admin-token",
        Some(&json!({"project_id": fixture.project})),
    );
    assert_eq!(status, 200, "{revoked}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "revoke must not wait for the verification check"
    );
    assert_eq!(revoked["changed"], true, "{revoked}");
    assert_eq!(revoked["cancelled_count"], 1, "{revoked}");
    let affected = revoked["affected_runs"].as_array().unwrap();
    assert_eq!(affected[0]["kind"], "verification", "{revoked}");
    let (status, verification) = verification.join().expect("verification thread");
    assert_eq!(status, 200, "{verification}");
    assert_eq!(verification["verdict"]["acceptance"], false, "{verification}");
    assert_eq!(verification["checks"][0]["state"], "cancelled", "{verification}");
    assert_eq!(
        get_changeset_snapshot_state(&fixture),
        "failed",
        "a cancelled verification must fail the changeset"
    );
}
