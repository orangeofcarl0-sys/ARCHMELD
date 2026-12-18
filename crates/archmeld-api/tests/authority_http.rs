// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! ADR-074: principal capabilities, project scope, the access audit and the
//! live workspace allowlist.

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
    stderr: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(state: &Path, extra: &[&str], workspaces: &[&Path]) -> Server {
    let stderr = state.join("server.stderr.log");
    let mut command = Command::new(env!("CARGO_BIN_EXE_archmeld-serve"));
    command
        .arg("--state")
        .arg(state)
        .args(["--port", "0"])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::from(fs::File::create(&stderr).unwrap()));
    for workspace in workspaces {
        command.arg("--allow-workspace").arg(workspace);
    }
    let mut child = command.spawn().expect("spawn server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("announcement");
    let announcement: Value = serde_json::from_str(line.trim()).expect("announcement json");
    Server {
        child,
        endpoint: announcement["endpoint"].as_str().unwrap().to_string(),
        stderr,
    }
}

impl Server {
    fn stderr_text(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }
}

fn request(
    server: &Server,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let address = server.endpoint.trim_start_matches("http://");
    let mut stream = TcpStream::connect(address).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let payload = body.map(Value::to_string).unwrap_or_default();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if let Some(token) = token {
        request.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(&payload);
    stream.write_all(request.as_bytes()).expect("write");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read");
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let value = serde_json::from_str(body).unwrap_or(Value::Null);
    (status, value)
}

fn state_with_project() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let root = dir.path().join("repo");
    fs::create_dir_all(&root).unwrap();
    let mut store = Store::open(&state).unwrap();
    store.ensure_project("project.authz", "expedition").unwrap();
    (dir, state, root)
}

fn approve_body() -> Value {
    json!({
        "project_id": "project.authz",
        "changeset_id": "cs.authz",
        "expected_revision": 1,
        "prepared_digest": format!("sha256:{}", "0".repeat(64)),
        "actor": "<identity>",
        "idempotency_key": "approve-authz",
    })
}

#[test]
fn capabilities_reject_read_and_misassigned_roles() {
    let (_dir, state, root) = state_with_project();
    let server = start(
        &state,
        &[
            "--principal",
            "read:reader:r-secret",
            "--principal",
            "propose:writer:w-secret",
            "--principal",
            "approve:approver:a-secret",
            "--principal",
            "execute:runner:e-secret",
            "--principal",
            "admin:boss:x-secret",
        ],
        &[&root],
    );

    let (status, body) = request(
        &server,
        "POST",
        "/v1/changesets/cs.authz/approve",
        Some("r-secret"),
        Some(&approve_body()),
    );
    assert_eq!(status, 403, "{body}");
    assert!(body.to_string().contains("Approve"), "{body}");

    let (status, _) = request(
        &server,
        "POST",
        "/v1/changesets/cs.authz/approve",
        Some("w-secret"),
        Some(&approve_body()),
    );
    assert_eq!(status, 403, "propose may not approve");

    let mut apply = approve_body();
    apply["approval_id"] = json!("approval.missing");
    apply["workspace_handle"] = json!("ws.notlive");
    let (status, body) = request(
        &server,
        "POST",
        "/v1/changesets/cs.authz/apply",
        Some("a-secret"),
        Some(&apply),
    );
    assert_eq!(status, 403, "approve may not execute: {body}");

    let (status, _) = request(
        &server,
        "POST",
        "/v1/changesets/cs.authz/approve",
        Some("x-secret"),
        Some(&approve_body()),
    );
    assert_eq!(
        status, 404,
        "a full principal reaches the handler, which reports the missing changeset"
    );
    assert!(
        !server.stderr_text().contains("panicked"),
        "{}",
        server.stderr_text()
    );
}

#[test]
fn scoped_read_is_limited_to_its_project() {
    let (_dir, state, root) = state_with_project();
    let server = start(
        &state,
        &["--principal", "read:scoped:s-secret@project.authz"],
        &[&root],
    );

    let (status, _) = request(&server, "GET", "/v1/status?project_id=project.authz", Some("s-secret"), None);
    assert_eq!(status, 200, "the authorized project is readable");

    let (status, body) = request(
        &server,
        "GET",
        "/v1/status?project_id=project.other",
        Some("s-secret"),
        None,
    );
    assert_eq!(status, 403, "{body}");
    assert!(body.to_string().contains("scope_denied"), "{body}");

    let (status, _) = request(&server, "GET", "/v1/status", Some("s-secret"), None);
    assert_eq!(status, 403, "a scoped credential must name its project");

    let (status, _) = request(&server, "GET", "/v1/events", Some("s-secret"), None);
    assert_eq!(status, 403, "a scoped credential may not use a global route");
}

#[test]
fn audit_records_authenticated_calls_and_is_admin_only() {
    let (_dir, state, root) = state_with_project();
    let server = start(
        &state,
        &[
            "--principal",
            "admin:boss:x-secret",
            "--principal",
            "read:reader:r-secret",
        ],
        &[&root],
    );
    let (status, _) = request(
        &server,
        "GET",
        "/v1/status?project_id=project.authz",
        Some("r-secret"),
        None,
    );
    assert_eq!(status, 200);

    let (status, audit) = request(&server, "GET", "/v1/audit/access", Some("x-secret"), None);
    assert_eq!(status, 200, "{audit}");
    let entries = audit["entries"].as_array().unwrap();
    assert!(entries.iter().any(|entry| {
        entry["path"] == "/v1/status"
            && entry["principal_name"] == "reader"
            && entry["project_id"] == "project.authz"
            && entry["status"] == 200
    }), "{audit}");

    let (status, body) = request(&server, "GET", "/v1/audit/access", Some("r-secret"), None);
    assert_eq!(status, 403, "read may not read the audit: {body}");
}

#[test]
fn apply_rejects_a_handle_outside_the_live_allowlist() {
    let (_dir, state, root) = state_with_project();
    let mut apply = approve_body();
    apply["approval_id"] = json!("approval.missing");
    apply["workspace_handle"] = json!("ws.from-an-earlier-server");
    {
        let server = start(&state, &["--token", "admin-token"], &[&root]);
        let (status, body) = request(
            &server,
            "POST",
            "/v1/changesets/cs.authz/apply",
            Some("admin-token"),
            Some(&apply),
        );
        assert_eq!(status, 403, "{body}");
        assert!(body.to_string().contains("allow-workspace"), "{body}");
    }
    {
        let server = start(
            &state,
            &["--token", "admin-token", "--allow-persisted-workspaces"],
            &[&root],
        );
        let (status, body) = request(
            &server,
            "POST",
            "/v1/changesets/cs.authz/apply",
            Some("admin-token"),
            Some(&apply),
        );
        assert_ne!(status, 403, "the explicit override skips the live check: {body}");
    }
}

fn start_with_env(
    state: &Path,
    extra: &[&str],
    workspaces: &[&Path],
    envs: &[(&str, &str)],
) -> Server {
    let stderr = state.join("server.stderr.log");
    let mut command = Command::new(env!("CARGO_BIN_EXE_archmeld-serve"));
    command
        .arg("--state")
        .arg(state)
        .args(["--port", "0"])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::from(fs::File::create(&stderr).unwrap()));
    for (key, value) in envs {
        command.env(key, value);
    }
    for workspace in workspaces {
        command.arg("--allow-workspace").arg(workspace);
    }
    let mut child = command.spawn().expect("spawn server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("announcement");
    let announcement: Value = serde_json::from_str(line.trim()).expect("announcement json");
    Server {
        child,
        endpoint: announcement["endpoint"].as_str().unwrap().to_string(),
        stderr,
    }
}

#[test]
fn env_credentials_authenticate_and_stable_ids_survive_secret_rotation() {
    let (_dir, state, root) = state_with_project();
    {
        let server = start_with_env(
            &state,
            &[],
            &[&root],
            &[("ARCHMELD_TOKEN", "env-admin-token")],
        );
        let (status, body) = request(
            &server,
            "GET",
            "/v1/status?project_id=project.authz",
            Some("env-admin-token"),
            None,
        );
        assert_eq!(status, 200, "{body}");
        let (status, _) = request(
            &server,
            "GET",
            "/v1/status?project_id=project.authz",
            Some("wrong-token"),
            None,
        );
        assert_eq!(status, 403);
        let (status, capabilities) =
            request(&server, "GET", "/v1/audit/access", Some("env-admin-token"), None);
        assert_eq!(status, 200, "{capabilities}");
    }
    {
        let server = start_with_env(
            &state,
            &[],
            &[&root],
            &[("ARCHMELD_PRINCIPALS", "read:reader:secret-one")],
        );
        let (status, body) = request(
            &server,
            "GET",
            "/v1/status?project_id=project.authz",
            Some("secret-one"),
            None,
        );
        assert_eq!(status, 200, "{body}");
    }
    {
        let server = start_with_env(
            &state,
            &[],
            &[&root],
            &[("ARCHMELD_PRINCIPALS", "read:reader:secret-two")],
        );
        let (status, body) = request(
            &server,
            "GET",
            "/v1/status?project_id=project.authz",
            Some("secret-two"),
            None,
        );
        assert_eq!(status, 200, "{body}");
    }
    let store = Store::open(&state).unwrap();
    let audit = store.list_access_audit(0, 200).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for entry in audit["entries"].as_array().unwrap() {
        if entry["principal_name"] == "reader" && entry["path"] == "/v1/status" {
            if let Some(id) = entry["principal_id"].as_str() {
                ids.insert(id.to_string());
            }
        }
    }
    assert_eq!(
        ids.len(),
        1,
        "rotating the secret must keep the principal id stable: {audit}"
    );
}

#[test]
fn principal_ids_stay_stable_when_a_secret_rotates() {
    use archmeld_api::authority::{parse_principal, Authority};
    let first = parse_principal("approve:approver:secret-one").unwrap();
    let rotated = parse_principal("approve:approver:secret-two").unwrap();
    assert_eq!(first.id, rotated.id, "id must not be derived from the secret");
    assert_ne!(
        first.id,
        parse_principal("admin:approver:secret-one").unwrap().id
    );
    let authority = Authority::from_args(
        false,
        None,
        &["approve:approver:secret-one".to_string()],
    )
    .unwrap();
    assert!(authority.authenticate(Some("secret-one")).is_some());
    assert!(authority.authenticate(Some("secret-two")).is_none());
    let rotated_authority = Authority::from_args(
        false,
        None,
        &["approve:approver:secret-two".to_string()],
    )
    .unwrap();
    assert_eq!(
        authority.authenticate(Some("secret-one")).unwrap().id,
        rotated_authority
            .authenticate(Some("secret-two"))
            .unwrap()
            .id
    );
}

#[test]
fn duplicate_principal_names_are_rejected() {
    use archmeld_api::authority::Authority;
    let error = Authority::from_args(
        false,
        None,
        &[
            "read:same:secret-a".to_string(),
            "approve:same:secret-b".to_string(),
        ],
    )
    .unwrap_err();
    assert!(error.contains("more than once"), "{error}");
}
