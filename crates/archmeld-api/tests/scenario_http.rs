// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Real HTTP test for B016 scenario jobs: explicit grant, authorized workspace
//! cwd, persisted run, and refusal without a grant.

use archmeld_core::bridge::{import_codegraph_export, BridgeConfig};
use archmeld_core::hash;
use archmeld_core::snapshot::{capture_snapshot, SnapshotInputs, SnapshotOptions};
use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const PROJECT: &str = "project.http.scenario";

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

fn start(state: &Path, workspace: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_archmeld-serve"))
        .arg("--state")
        .arg(state)
        .args(["--port", "0", "--no-auth", "--allow-workspace"])
        .arg(workspace)
        .arg("--allow-scenario-execution")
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

fn http(server: &Server, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    http_at(&server.endpoint, method, path, body)
}

fn issue_grant(server: &Server, handle: &str, snapshot: &str, grant_id: &str) {
    let body = json!({
        "project_id": PROJECT,
        "kind": "scenario",
        "workspace_handle": handle,
        "snapshot_id": snapshot,
        "reason": "http test",
        "idempotency_key": format!("issue-{grant_id}"),
        "grant_id": grant_id,
    });
    let (status, value) = http(server, "POST", "/v1/grants", Some(&body));
    assert_eq!(status, 200, "{value}");
}

fn http_at(endpoint: &str, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let address = endpoint.trim_start_matches("http://");
    let mut stream = TcpStream::connect(address).expect("connect");
    let payload = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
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
    let body = if response.contains("Transfer-Encoding: chunked") {
        decode_chunked(&body)
    } else {
        body
    };
    let value = serde_json::from_str(&body).unwrap_or_else(|_| json!({"raw": body}));
    (status, value)
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((size_line, tail)) = rest.split_once("\r\n") else {
            break;
        };
        let size = usize::from_str_radix(size_line.trim(), 16).unwrap_or(0);
        if size == 0 || tail.len() < size {
            break;
        }
        out.push_str(&tail[..size]);
        rest = tail[size..].trim_start_matches("\r\n");
    }
    out
}

#[test]
fn scenario_http_requires_grant_and_persists_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("app.py"), "print('hello')\n").unwrap();
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "scenario-http"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    drop(store);
    let canonical = root.canonicalize().unwrap();
    let digest = hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    let server = start(&state, &canonical);
    issue_grant(&server, &handle, &snapshot.snapshot_id, "grant.http.test");
    let body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot.snapshot_id,
        "workspace_handle": handle,
        "cwd": canonical.to_string_lossy(),
        "argv": ["python", "-c", "print(7)"],
        "timeout_ms": 10000,
        "execution_grant": {"grant_id": "grant.http.test"},
        "run_id": "run.http.scenario.1",
    });
    let (status, run) = http(&server, "POST", "/v1/scenarios", Some(&body));
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["completion"], "succeeded");
    assert_eq!(run["exit_code"], 0);
    assert!(run["stdout"]["digest"].as_str().unwrap().starts_with("sha256:"));
    let (status, fetched) = http(
        &server,
        "GET",
        "/v1/scenarios/run.http.scenario.1?project_id=project.http.scenario",
        None,
    );
    assert_eq!(status, 200, "{fetched}");
    assert_eq!(fetched["run_id"], "run.http.scenario.1");

    let mut denied = body.clone();
    denied["execution_grant"] = json!({"grant_id": "grant.http.missing"});
    denied["run_id"] = json!("run.http.scenario.denied");
    let (status, error) = http(&server, "POST", "/v1/scenarios", Some(&denied));
    assert_eq!(status, 403, "{error}");
    assert_eq!(error["code"], "permission_denied");

    let mut escaped = body.clone();
    escaped["cwd"] = json!(dir.path().parent().unwrap().to_string_lossy());
    escaped["run_id"] = json!("run.http.scenario.escaped");
    let (status, error) = http(&server, "POST", "/v1/scenarios", Some(&escaped));
    assert_eq!(status, 400, "{error}");
}

#[test]
fn scenario_http_sandbox_uses_the_snapshot_and_rejects_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("app.py"), "print('hello')\n").unwrap();
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "scenario-http-sandbox"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    drop(store);
    // The live workspace moves on; the sandbox must still read the snapshot.
    fs::write(root.join("app.py"), "print('live')\n").unwrap();
    let canonical = root.canonicalize().unwrap();
    let digest = hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    let server = start(&state, &canonical);
    issue_grant(
        &server,
        &handle,
        &snapshot.snapshot_id,
        "grant.http.sandbox",
    );
    let body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot.snapshot_id,
        "workspace_handle": handle,
        "cwd": canonical.to_string_lossy(),
        "argv": ["python", "-c", "import pathlib; assert pathlib.Path('app.py').read_text() == \"print('hello')\\n\"; print('http-copy-ok')"],
        "timeout_ms": 10000,
        "execution_grant": {"grant_id": "grant.http.sandbox"},
        "run_id": "run.http.scenario.sandbox",
        "sandbox": {"mode": "workspace_copy", "include": ["app.py"], "exclude": []},
    });
    let (status, run) = http(&server, "POST", "/v1/scenarios", Some(&body));
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["completion"], "succeeded", "{run}");
    assert_eq!(run["sandbox"]["mode"], "workspace_copy");
    assert_eq!(run["sandbox"]["isolated"], true);
    assert_eq!(run["sandbox"]["file_count"], 1);
    assert_eq!(run["sandbox"]["retained"], false);
    assert_eq!(
        fs::read_to_string(root.join("app.py")).unwrap(),
        "print('live')\n"
    );

    let mut unknown = body.clone();
    unknown["run_id"] = json!("run.http.scenario.unknown");
    unknown["sandbox"]["api_key"] = json!("must-not-be-accepted");
    let (status, error) = http(&server, "POST", "/v1/scenarios", Some(&unknown));
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["code"], "invalid_request");

    let mut unpinned = body.clone();
    unpinned["run_id"] = json!("run.http.scenario.unpinned");
    unpinned["sandbox"] = json!({
        "mode": "container",
        "include": ["app.py"],
        "exclude": [],
        "image": "debian:latest",
        "network": "none",
    });
    let (status, error) = http(&server, "POST", "/v1/scenarios", Some(&unpinned));
    assert_eq!(status, 400, "{error}");
    assert!(
        error["message"].as_str().unwrap_or("").contains("digest-pinned"),
        "{error}"
    );
}

#[test]
fn queries_do_not_wait_for_a_long_scenario_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("app.py"), "print('hello')\n").unwrap();
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "scenario-http-concurrency"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    drop(store);
    let canonical = root.canonicalize().unwrap();
    let digest = hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    let server = start(&state, &canonical);
    issue_grant(&server, &handle, &snapshot.snapshot_id, "grant.http.long");
    let endpoint = server.endpoint.clone();
    let scenario_body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot.snapshot_id,
        "workspace_handle": handle,
        "cwd": canonical.to_string_lossy(),
        "argv": ["python", "-c", "import time; time.sleep(10)"],
        "timeout_ms": 15000,
        "execution_grant": {"grant_id": "grant.http.long"},
        "run_id": "run.http.scenario.long",
    });
    let scenario = std::thread::spawn(move || {
        http_at(&endpoint, "POST", "/v1/scenarios", Some(&scenario_body))
    });
    std::thread::sleep(std::time::Duration::from_millis(600));
    let query_body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot.snapshot_id,
        "kind": "symbols",
        "query": "anything",
        "entity_ids": [],
        "relation_kinds": [],
        "max_nodes": 10,
        "max_depth": 0,
        "cursor": null,
    });
    let started = std::time::Instant::now();
    let (status, query) = http(&server, "POST", "/v1/query", Some(&query_body));
    let elapsed = started.elapsed();
    assert_eq!(status, 200, "{query}");
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "query waited for the scenario run: {elapsed:?}"
    );
    let started = std::time::Instant::now();
    let (status, cancelled) = http(
        &server,
        "POST",
        "/v1/scenarios/run.http.scenario.long/cancel",
        Some(&json!({"project_id": PROJECT})),
    );
    let cancel_elapsed = started.elapsed();
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["cancelled"], true, "{cancelled}");
    assert!(
        cancel_elapsed < std::time::Duration::from_secs(2),
        "cancel waited for the scenario run: {cancel_elapsed:?}"
    );
    let (status, run) = scenario.join().expect("scenario thread");
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["completion"], "cancelled", "{run}");
    assert_eq!(run["cancelled"], true, "{run}");
}

#[test]
fn status_and_workspace_review_are_read_only_http_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.py"), "def alpha():\n    return 1\n").unwrap();
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "review-http"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    let config_digest = snapshot.snapshot["config_digest"]
        .as_str()
        .unwrap()
        .to_string();
    let node = json!({
        "type":"node","id":1,"node_type":"Function","properties":{
            "path": root.join("src/a.py").to_string_lossy(),
            "name":"alpha","line_start":1,"line_end":2
        }
    });
    import_codegraph_export(
        &mut store,
        &BridgeConfig {
            project_id: PROJECT,
            snapshot_id: &snapshot.snapshot_id,
            config_digest: &config_digest,
            run_id: "run.http.review",
            workspace_root: Some(&root),
            max_entities_per_batch: 500,
            max_relations_per_batch: 2000,
        },
        &snapshot.files,
        &format!(
            "{}\n{}\n",
            json!({
                "type":"manifest","format":"archmeld-export-v1","source":"codegraph",
                "version":"0.2.0","node_count":1,"edge_count":0,"iteration":"real-iterators"
            }),
            node
        ),
    )
    .unwrap();
    drop(store);
    fs::write(root.join("src/a.py"), "def alpha():\n    return 2\n").unwrap();
    let canonical = root.canonicalize().unwrap();
    let digest = hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    let server = start(&state, &canonical);
    let (status, review) = http(
        &server,
        "POST",
        "/v1/reviews/workspace-diff",
        Some(&json!({
            "project_id": PROJECT,
            "workspace_handle": handle,
        })),
    );
    assert_eq!(status, 200, "{review}");
    assert_eq!(review["state"], "changed");
    assert_eq!(review["files"][0]["path"], "src/a.py");
    assert_eq!(review["files"][0]["entities"][0]["state"], "changed");
    assert_eq!(review["verification"]["state"], "not_run");
    assert_eq!(review["source_mutation"], "none");

    let (status, report) = http(
        &server,
        "GET",
        &format!("/v1/status?project_id={PROJECT}&workspace_handle={handle}"),
        None,
    );
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["projects"][0]["latest_snapshot_id"], snapshot.snapshot_id);
    assert_eq!(report["projects"][0]["freshness"]["state"], "changed");
    assert_eq!(report["projects"][0]["counts"]["entities"], 1);

    let (status, denied) = http(
        &server,
        "POST",
        "/v1/reviews/workspace-diff",
        Some(&json!({
            "project_id": PROJECT,
            "workspace_handle": "ws.not-authorized",
        })),
    );
    assert_eq!(status, 403, "{denied}");
    assert_eq!(denied["code"], "permission_denied");
}

fn fixture_with_grant(grant_id: &str) -> (tempfile::TempDir, Server, PathBuf, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("app.py"), "print('hello')\n").unwrap();
    let state = dir.path().join("state");
    let mut store = Store::open(&state).unwrap();
    store.ensure_project(PROJECT, "expedition").unwrap();
    let snapshot = capture_snapshot(
        &mut store,
        PROJECT,
        &root,
        &SnapshotInputs {
            build_config: json!({"variant": "scenario-http-revoke"}),
            environment: json!({"os": "test"}),
        },
        &SnapshotOptions {
            include_untracked: true,
            ..SnapshotOptions::default()
        },
    )
    .unwrap();
    drop(store);
    let canonical = root.canonicalize().unwrap();
    let digest = hash::digest_bytes(canonical.to_string_lossy().as_bytes());
    let handle = format!("ws.{}", &digest.trim_start_matches("sha256:")[..16]);
    let server = start(&state, &canonical);
    issue_grant(&server, &handle, &snapshot.snapshot_id, grant_id);
    (dir, server, canonical, snapshot.snapshot_id.clone())
}

#[test]
fn grant_revoke_cancels_running_scenario_and_is_idempotent() {
    let (_dir, server, root, snapshot_id) = fixture_with_grant("grant.http.revoke");
    let endpoint = server.endpoint.clone();
    let body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot_id,
        "workspace_handle": format!(
            "ws.{}",
            &hash::digest_bytes(root.canonicalize().unwrap().to_string_lossy().as_bytes())
                .trim_start_matches("sha256:")[..16]
        ),
        "cwd": root.to_string_lossy(),
        "argv": ["python", "-c", "import time; time.sleep(30)"],
        "timeout_ms": 40000,
        "execution_grant": {"grant_id": "grant.http.revoke"},
        "run_id": "run.http.scenario.revoked",
    });
    let scenario = std::thread::spawn(move || {
        http_at(&endpoint, "POST", "/v1/scenarios", Some(&body))
    });
    std::thread::sleep(std::time::Duration::from_millis(700));
    let revoked = http(
        &server,
        "POST",
        "/v1/grants/grant.http.revoke/revoke",
        Some(&json!({"project_id": PROJECT})),
    );
    assert_eq!(revoked.0, 200, "{}", revoked.1);
    assert_eq!(revoked.1["changed"], true, "{}", revoked.1);
    assert_eq!(revoked.1["cancelled_count"], 1, "{}", revoked.1);
    let affected = revoked.1["affected_runs"].as_array().unwrap();
    assert_eq!(affected[0]["kind"], "scenario");
    assert_eq!(affected[0]["run_id"], "run.http.scenario.revoked");
    let (status, run) = scenario.join().expect("scenario thread");
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["completion"], "cancelled", "{run}");
    assert_eq!(run["cancelled"], true, "{run}");
    let (status, second) = http(
        &server,
        "POST",
        "/v1/grants/grant.http.revoke/revoke",
        Some(&json!({"project_id": PROJECT})),
    );
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["changed"], false, "{second}");
    assert_eq!(second["cancelled_count"], 0, "{second}");
    assert!(second["affected_runs"].as_array().unwrap().is_empty());
}

#[test]
fn cli_grant_revoke_cancels_http_scenario_cross_process() {
    let (dir, server, root, snapshot_id) = fixture_with_grant("grant.http.cross");
    let endpoint = server.endpoint.clone();
    let handle = format!(
        "ws.{}",
        &hash::digest_bytes(root.canonicalize().unwrap().to_string_lossy().as_bytes())
            .trim_start_matches("sha256:")[..16]
    );
    let body = json!({
        "project_id": PROJECT,
        "snapshot_id": snapshot_id,
        "workspace_handle": handle,
        "cwd": root.to_string_lossy(),
        "argv": ["python", "-c", "import time; time.sleep(30)"],
        "timeout_ms": 40000,
        "execution_grant": {"grant_id": "grant.http.cross"},
        "run_id": "run.http.scenario.cross",
    });
    let scenario = std::thread::spawn(move || {
        http_at(&endpoint, "POST", "/v1/scenarios", Some(&body))
    });
    std::thread::sleep(std::time::Duration::from_millis(700));
    let output = Command::new(env!("CARGO_BIN_EXE_archmeld"))
        .args([
            "grant",
            "revoke",
            "--state",
            &dir.path().join("state").to_string_lossy(),
            "--project",
            PROJECT,
            "--grant-id",
            "grant.http.cross",
        ])
        .output()
        .expect("run grant revoke");
    assert!(
        output.status.success(),
        "grant revoke failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let revoked: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(revoked["changed"], true, "{revoked}");
    assert_eq!(revoked["cancelled_count"], 1, "{revoked}");
    let (status, run) = scenario.join().expect("scenario thread");
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["completion"], "cancelled", "{run}");
    assert_eq!(run["cancelled"], true, "{run}");
}
