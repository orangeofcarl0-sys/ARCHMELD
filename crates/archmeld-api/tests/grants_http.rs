// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Stored execution grants over HTTP: issuance, listing, revocation and the
//! scenario/verify enforcement path.

use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const SNAPSHOT: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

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

fn start(state: &Path, extra: &[&str], workspaces: &[&Path]) -> Server {
    let mut command = Command::new(env!("CARGO_BIN_EXE_archmeld-serve"));
    command
        .arg("--state")
        .arg(state)
        .args(["--port", "0"])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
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
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let root = dir.path().join("repo");
    fs::create_dir_all(&root).unwrap();
    {
        let mut store = Store::open(&state).unwrap();
        store.ensure_project("project.grant.http", "expedition").unwrap();
    }
    let canonical = root.canonicalize().unwrap();
    let digest = archmeld_core::hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    (dir, state, root, handle)
}

#[test]
fn grants_can_be_issued_listed_revoked_and_are_enforced_by_scenario() {
    let (_dir, state, root, handle) = fixture();
    let server = start(
        &state,
        &["--token", "admin-token", "--allow-scenario-execution"],
        &[&root],
    );
    let grant = json!({
        "project_id": "project.grant.http",
        "kind": "scenario",
        "workspace_handle": handle,
        "snapshot_id": SNAPSHOT,
        "reason": "run the fixture",
        "idempotency_key": "http-grant-1",
        "grant_id": "grant.http.one",
    });
    let (status, body) = request(&server, "POST", "/v1/grants", Some("admin-token"), Some(&grant));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["grant_id"], "grant.http.one");
    assert_eq!(body["issued_by"], "operator");

    let (status, listed) = request(
        &server,
        "GET",
        "/v1/grants?project_id=project.grant.http",
        Some("admin-token"),
        None,
    );
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["count"], 1);

    let scenario = json!({
        "project_id": "project.grant.http",
        "snapshot_id": SNAPSHOT,
        "workspace_handle": handle,
        "argv": ["true"],
        "execution_grant": {"grant_id": "grant.http.one"},
    });
    let (status, body) = request(
        &server,
        "POST",
        "/v1/scenarios",
        Some("admin-token"),
        Some(&scenario),
    );
    assert_eq!(
        status, 404,
        "the stored grant passes and the missing snapshot is reported: {body}"
    );

    let (status, revoked) = request(
        &server,
        "POST",
        "/v1/grants/grant.http.one/revoke",
        Some("admin-token"),
        Some(&json!({"project_id": "project.grant.http"})),
    );
    assert_eq!(status, 200, "{revoked}");
    assert_eq!(revoked["changed"], true);

    let (status, body) = request(
        &server,
        "POST",
        "/v1/scenarios",
        Some("admin-token"),
        Some(&scenario),
    );
    assert_eq!(status, 403, "a revoked grant is rejected: {body}");
    assert!(body.to_string().contains("grant_rejected"), "{body}");
}

#[test]
fn scenario_http_is_opt_in_and_issuance_needs_approve() {
    let (_dir, state, root, handle) = fixture();
    {
        let server = start(
            &state,
            &[
                "--token",
                "admin-token",
                "--principal",
                "read:reader:r-secret",
            ],
            &[&root],
        );
        let grant = json!({
            "project_id": "project.grant.http",
            "kind": "scenario",
            "workspace_handle": handle,
            "reason": "reader may not issue",
            "idempotency_key": "http-grant-read",
        });
        let (status, body) = request(&server, "POST", "/v1/grants", Some("r-secret"), Some(&grant));
        assert_eq!(status, 403, "{body}");

        let scenario = json!({
            "project_id": "project.grant.http",
            "snapshot_id": SNAPSHOT,
            "workspace_handle": handle,
            "argv": ["true"],
            "execution_grant": {"grant_id": "grant.http.none"},
        });
        let (status, body) = request(
            &server,
            "POST",
            "/v1/scenarios",
            Some("admin-token"),
            Some(&scenario),
        );
        assert_eq!(status, 403, "HTTP execution is off by default: {body}");
        assert!(
            body.to_string().contains("--allow-scenario-execution"),
            "{body}"
        );
    }
}

#[test]
fn grant_http_enforces_ttl_policy_and_allows_admin_overrides() {
    let (_dir, state, root, handle) = fixture();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    {
        let server = start(&state, &["--principal", "approve:approver:a-secret"], &[&root]);
        let mut grant = json!({
            "project_id": "project.grant.http",
            "kind": "scenario",
            "workspace_handle": handle,
            "snapshot_id": SNAPSHOT,
            "reason": "default lifetime",
            "idempotency_key": "http-ttl-default",
            "grant_id": "grant.http.ttl.default",
        });
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("a-secret"), Some(&grant));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["expires_source"], "default", "{body}");
        let expiry = body["expires_at"].as_i64().unwrap();
        assert!((expiry - (now + 3600)).abs() <= 10, "{body}");

        let mut over = grant.clone();
        over["grant_id"] = json!("grant.http.ttl.over");
        over["idempotency_key"] = json!("http-ttl-over");
        over["expires_in_seconds"] = json!(8 * 24 * 3600);
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("a-secret"), Some(&over));
        assert_eq!(status, 403, "{body}");
        assert!(body.to_string().contains("grant_ttl_exceeded"), "{body}");

        let mut no_expiry = grant.clone();
        no_expiry["grant_id"] = json!("grant.http.ttl.noexpiry");
        no_expiry["idempotency_key"] = json!("http-ttl-noexpiry");
        no_expiry["no_expiry"] = json!(true);
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("a-secret"), Some(&no_expiry));
        assert_eq!(status, 403, "{body}");
        assert!(body.to_string().contains("grant_policy"), "{body}");

        let mut verification_over = grant.clone();
        verification_over["kind"] = json!("verification");
        verification_over["grant_id"] = json!("grant.http.ttl.verover");
        verification_over["idempotency_key"] = json!("http-ttl-verover");
        verification_over["expires_in_seconds"] = json!(31 * 24 * 3600);
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("a-secret"), Some(&verification_over));
        assert_eq!(status, 403, "{body}");
        assert!(body.to_string().contains("grant_ttl_exceeded"), "{body}");

        grant["grant_id"] = json!("grant.http.ttl.after");
        grant["idempotency_key"] = json!("http-ttl-after");
        grant["expires_in_seconds"] = json!(90);
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("a-secret"), Some(&grant));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["expires_source"], "explicit", "{body}");
    }
    {
        let server = start(&state, &["--token", "admin-token"], &[&root]);
        let mut no_expiry = json!({
            "project_id": "project.grant.http",
            "kind": "scenario",
            "workspace_handle": handle,
            "snapshot_id": SNAPSHOT,
            "reason": "admin no expiry",
            "idempotency_key": "http-admin-noexpiry",
            "grant_id": "grant.http.admin.noexpiry",
            "no_expiry": true,
        });
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("admin-token"), Some(&no_expiry));
        assert_eq!(status, 200, "{body}");
        assert!(body["expires_at"].is_null(), "{body}");
        assert_eq!(body["expires_source"], "admin_no_expiry", "{body}");
        assert!(body["policy_exception"].is_string(), "{body}");

        no_expiry["kind"] = json!("verification");
        no_expiry["grant_id"] = json!("grant.http.admin.over");
        no_expiry["idempotency_key"] = json!("http-admin-over");
        no_expiry["no_expiry"] = json!(false);
        no_expiry["expires_in_seconds"] = json!(31 * 24 * 3600);
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("admin-token"), Some(&no_expiry));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["expires_source"], "admin_override", "{body}");
        assert!(body["policy_exception"].is_string(), "{body}");

        let renewal = json!({
            "project_id": "project.grant.http",
            "kind": "scenario",
            "workspace_handle": handle,
            "snapshot_id": SNAPSHOT,
            "reason": "renewed",
            "idempotency_key": "http-renewed",
            "grant_id": "grant.http.renewed",
            "renewed_from": "grant.http.ttl.default",
        });
        let (status, body) =
            request(&server, "POST", "/v1/grants", Some("admin-token"), Some(&renewal));
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["renewed_from"], "grant.http.ttl.default", "{body}");

        let (status, listed) = request(
            &server,
            "GET",
            "/v1/grants?project_id=project.grant.http",
            Some("admin-token"),
            None,
        );
        assert_eq!(status, 200, "{listed}");
        assert!(listed["grants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|grant| grant["grant_id"] == "grant.http.admin.noexpiry"
                && grant["expires_source"] == "admin_no_expiry"));
    }
}
