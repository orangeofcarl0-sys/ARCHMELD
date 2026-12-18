// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Caller identity, capability and scope checks for the local HTTP API.
//!
//! The router is classified in `docs/archmeld/contracts/surface-effects.json`.
//! That file is compiled in, so a route that is not classified is denied; the
//! fast lane fails when the manifest and the router drift.

use archmeld_core::hash;
use crate::{ApiError, ApiState, MAX_BODY_BYTES};
use crate::host_is_loopback;
use archmeld_core::error::CoreError;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::atomic::Ordering;

use serde_json::Value;
use std::sync::OnceLock;

const SURFACE_EFFECTS: &str =
    include_str!("../../../docs/archmeld/contracts/surface-effects.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    Read,
    WriteState,
    Approve,
    Execute,
    LaunchProcess,
    WriteWorkspace,
    WriteExternal,
    HandleSecret,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeparationPolicy {
    SinglePrincipal,
    Enforced,
}

#[derive(Clone)]
pub struct Principal {
    pub id: String,
    pub name: String,
    pub role: String,
    pub capabilities: Vec<Capability>,
    pub projects: Vec<String>,
    pub handles: Vec<String>,
    credential_hash: String,
}

impl std::fmt::Debug for Principal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Principal")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("role", &self.role)
            .field("capabilities", &self.capabilities)
            .field("projects", &self.projects)
            .field("handles", &self.handles)
            .finish()
    }
}

impl Principal {
    pub fn has(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    pub fn scoped(&self) -> bool {
        !self.projects.is_empty() || !self.handles.is_empty()
    }

    pub fn permits_project(&self, project: Option<&str>) -> bool {
        if self.projects.is_empty() {
            return true;
        }
        project
            .map(|project| self.projects.iter().any(|allowed| allowed == project))
            .unwrap_or(false)
    }

    pub fn permits_handle(&self, handle: Option<&str>) -> bool {
        if self.handles.is_empty() {
            return true;
        }
        handle
            .map(|handle| self.handles.iter().any(|allowed| allowed == handle))
            .unwrap_or(false)
    }
}

#[derive(Debug)]
pub struct Authority {
    principals: Vec<Principal>,
    anonymous: Option<Principal>,
    separation: SeparationPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project,
    Workspace,
}

struct Entry {
    method: String,
    path: String,
    capabilities: Vec<Capability>,
    scope: Scope,
}

struct Effects {
    entries: Vec<Entry>,
}

fn effects() -> &'static Effects {
    static EFFECTS: OnceLock<Effects> = OnceLock::new();
    EFFECTS.get_or_init(|| {
        let value: Value = serde_json::from_str(SURFACE_EFFECTS).unwrap_or_else(|error| {
            // The manifest is embedded at build time and checked in the fast
            // lane; denying every route is the safe fallback if it is corrupt.
            eprintln!("error: embedded surface-effects.json is invalid: {error}");
            serde_json::json!({"http": []})
        });
        let mut entries = Vec::new();
        for entry in value["http"].as_array().into_iter().flatten() {
            let Some(method) = entry["method"].as_str() else {
                continue;
            };
            let Some(path) = entry["path"].as_str() else {
                continue;
            };
            let capabilities = entry["capabilities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| capability(item.as_str()?))
                .collect();
            let scope = match entry["scope"].as_str() {
                Some("project") => Scope::Project,
                Some("workspace") => Scope::Workspace,
                _ => Scope::Global,
            };
            entries.push(Entry {
                method: method.to_string(),
                path: path.to_string(),
                capabilities,
                scope,
            });
        }
        Effects { entries }
    })
}

fn capability(text: &str) -> Option<Capability> {
    match text {
        "read" => Some(Capability::Read),
        "write_state" => Some(Capability::WriteState),
        "approve" => Some(Capability::Approve),
        "execute" => Some(Capability::Execute),
        "launch_process" => Some(Capability::LaunchProcess),
        "write_workspace" => Some(Capability::WriteWorkspace),
        "write_external" => Some(Capability::WriteExternal),
        "handle_secret" => Some(Capability::HandleSecret),
        "admin" => Some(Capability::Admin),
        _ => None,
    }
}

fn capabilities_for(role: &str) -> Option<Vec<Capability>> {
    match role {
        "read" => Some(vec![Capability::Read]),
        "propose" => Some(vec![Capability::Read, Capability::WriteState]),
        "approve" => Some(vec![Capability::Read, Capability::Approve]),
        "execute" => Some(vec![
            Capability::Read,
            Capability::Execute,
            Capability::WriteState,
            Capability::WriteWorkspace,
            Capability::LaunchProcess,
            Capability::WriteExternal,
        ]),
        "admin" => Some(vec![
            Capability::Read,
            Capability::WriteState,
            Capability::Approve,
            Capability::Execute,
            Capability::LaunchProcess,
            Capability::WriteWorkspace,
            Capability::WriteExternal,
            Capability::HandleSecret,
            Capability::Admin,
        ]),
        _ => None,
    }
}

fn credential_digest(secret: &str) -> String {
    hash::digest_bytes(secret.as_bytes())
}

/// Stable identity derived from role and name, not from the rotating secret.
fn principal_id(role: &str, name: &str) -> String {
    let digest = hash::digest_bytes(format!("{role}:{name}").as_bytes());
    format!("pr.{}", &digest.trim_start_matches("sha256:")[..16])
}

/// Parse `role:name:secret[@project1,project2,ws.handle]`. The scope suffix is
/// optional; entries beginning with `ws.` are workspace handles.
pub fn parse_principal(spec: &str) -> Result<Principal, String> {
    let (head, scope) = match spec.split_once('@') {
        Some((head, scope)) => (head, Some(scope)),
        None => (spec, None),
    };
    let mut parts = head.splitn(3, ':');
    let role = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    let secret = parts.next().unwrap_or_default();
    if role.is_empty() || name.is_empty() || secret.is_empty() {
        return Err(format!(
            "principal {spec}: expected role:name:secret[@scope]"
        ));
    }
    let capabilities = capabilities_for(role)
        .ok_or_else(|| format!("principal {name}: unknown role {role}"))?;
    validate_name(name)?;
    let mut projects = Vec::new();
    let mut handles = Vec::new();
    for item in scope.unwrap_or("").split(',').filter(|item| !item.is_empty()) {
        if item.starts_with("ws.") {
            handles.push(item.to_string());
        } else {
            projects.push(item.to_string());
        }
    }
    Ok(Principal {
        id: principal_id(role, name),
        name: name.to_string(),
        role: role.to_string(),
        capabilities,
        projects,
        handles,
        credential_hash: credential_digest(secret),
    })
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.len() > 64
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(format!(
            "principal name {name}: use letters, digits, '.', '_' or '-' (max 64)"
        ));
    }
    Ok(())
}

impl Authority {
    /// `--token` stays the single full-authority operator. `--principal`
    /// entries add named roles; a duplicate secret is a configuration error.
    pub fn from_args(
        no_auth: bool,
        token: Option<String>,
        specs: &[String],
    ) -> Result<Self, String> {
        if no_auth {
            if !specs.is_empty() {
                return Err("--no-auth cannot be combined with --principal".to_string());
            }
            let anonymous = Principal {
                id: "pr.anonymous".to_string(),
                name: "anonymous".to_string(),
                role: "admin".to_string(),
                capabilities: capabilities_for("admin").unwrap_or_default(),
                projects: Vec::new(),
                handles: Vec::new(),
                credential_hash: String::new(),
            };
            return Ok(Self {
                principals: Vec::new(),
                anonymous: Some(anonymous),
                separation: SeparationPolicy::SinglePrincipal,
            });
        }
        let mut principals = Vec::new();
        if let Some(secret) = token {
            let capabilities = capabilities_for("admin").unwrap_or_default();
            principals.push(Principal {
                id: principal_id("admin", "operator"),
                name: "operator".to_string(),
                role: "admin".to_string(),
                capabilities,
                projects: Vec::new(),
                handles: Vec::new(),
                credential_hash: credential_digest(&secret),
            });
        }
        for spec in specs {
            principals.push(parse_principal(spec)?);
        }
        if principals.is_empty() {
            return Err("no principal configured; pass --token or --principal".to_string());
        }
        for (index, principal) in principals.iter().enumerate() {
            if principals[..index]
                .iter()
                .any(|other| other.credential_hash == principal.credential_hash)
            {
                return Err(format!(
                    "principal {} reuses a secret already assigned to another principal",
                    principal.name
                ));
            }
            if principals[..index]
                .iter()
                .any(|other| other.name == principal.name)
            {
                return Err(format!(
                    "principal name {} is configured more than once",
                    principal.name
                ));
            }
        }
        let separation = if principals.len() >= 2 {
            SeparationPolicy::Enforced
        } else {
            SeparationPolicy::SinglePrincipal
        };
        Ok(Self {
            principals,
            anonymous: None,
            separation,
        })
    }

    pub fn authenticate(&self, secret: Option<&str>) -> Option<&Principal> {
        if let Some(anonymous) = &self.anonymous {
            return Some(anonymous);
        }
        let secret = secret?;
        let credential_hash = credential_digest(secret);
        self.principals
            .iter()
            .find(|principal| principal.credential_hash == credential_hash)
    }

    pub fn separation(&self) -> SeparationPolicy {
        self.separation
    }

    pub fn separation_enforced(&self) -> bool {
        self.separation == SeparationPolicy::Enforced
    }

    pub fn describe(&self) -> Value {
        let principals: Vec<Value> = self
            .principals
            .iter()
            .map(|principal| {
                serde_json::json!({
                    "name": principal.name,
                    "role": principal.role,
                    "principal_id": principal.id,
                    "projects": principal.projects,
                    "handles": principal.handles,
                })
            })
            .collect();
        serde_json::json!({
            "mode": if self.anonymous.is_some() { "disabled" } else { "bearer" },
            "principals": principals,
            "separation_of_duties": match self.separation {
                SeparationPolicy::Enforced => "enforced",
                SeparationPolicy::SinglePrincipal => "single_principal_override",
            },
        })
    }

    /// Look up the live route, then enforce capability and project/handle scope.
    pub fn authorize_route(
        &self,
        principal: &Principal,
        method: &str,
        path: &str,
        query: &str,
        body: Option<&Value>,
    ) -> Result<(), String> {
        let Some((entry, captures)) = find_route(method, path) else {
            return Err(format!(
                "permission_denied: {method} {path} is not classified in surface-effects.json"
            ));
        };
        for capability in &entry.capabilities {
            if !principal.has(*capability) {
                return Err(format!(
                    "permission_denied: {method} {path} requires {capability:?}"
                ));
            }
        }
        if principal.scoped() && entry.scope == Scope::Global {
            return Err(format!(
                "permission_denied: scope_denied: {} may not use the global route {method} {path}",
                principal.name
            ));
        }
        match entry.scope {
            Scope::Global => Ok(()),
            Scope::Project => {
                let project = capture(&captures, "project_id")
                    .or_else(|| query_value(query, "project_id"))
                    .or_else(|| body_string(body, "project_id"));
                if principal.permits_project(project.as_deref()) {
                    Ok(())
                } else {
                    Err(match project {
                        Some(project) => format!(
                            "permission_denied: scope_denied: principal {} is not authorized for project {project}",
                            principal.name
                        ),
                        None => "permission_denied: scope_denied: a project-scoped credential must name project_id"
                            .to_string(),
                    })
                }
            }
            Scope::Workspace => {
                let handle = capture(&captures, "workspace_handle")
                    .or_else(|| query_value(query, "workspace_handle"))
                    .or_else(|| body_string(body, "workspace_handle"));
                if principal.permits_handle(handle.as_deref()) {
                    Ok(())
                } else {
                    Err(match handle {
                        Some(handle) => format!(
                            "permission_denied: scope_denied: principal {} is not authorized for workspace {handle}",
                            principal.name
                        ),
                        None => "permission_denied: scope_denied: a workspace-scoped credential must name workspace_handle"
                            .to_string(),
                    })
                }
            }
        }
    }

    /// Whether the request body is needed for a scope check.
    pub fn needs_body(method: &str, path: &str) -> bool {
        match find_route(method, path) {
            Some((entry, _)) => entry.scope != Scope::Global && method != "GET",
            None => false,
        }
    }
}

fn find_route(method: &str, path: &str) -> Option<(&'static Entry, Vec<(String, String)>)> {
    effects()
        .entries
        .iter()
        .find_map(|entry| match_path(&entry.path, path).and_then(|captures| {
            (entry.method == method).then_some((entry, captures))
        }))
}

fn match_path(pattern: &str, path: &str) -> Option<Vec<(String, String)>> {
    let pattern_parts: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    let path_parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    if pattern_parts.len() != path_parts.len() {
        return None;
    }
    let mut captures = Vec::new();
    for (expected, actual) in pattern_parts.iter().zip(path_parts.iter()) {
        if let Some(name) = expected
            .strip_prefix('{')
            .and_then(|text| text.strip_suffix('}'))
        {
            captures.push((name.to_string(), (*actual).to_string()));
        } else if expected != actual {
            return None;
        }
    }
    Some(captures)
}

fn capture(captures: &[(String, String)], name: &str) -> Option<String> {
    captures
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name && !value.is_empty()).then(|| value.to_string())
    })
}

fn body_string(body: Option<&Value>, name: &str) -> Option<String> {
    body?.get(name)?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_map_to_capability_sets() {
        let read = parse_principal("read:reader:secret-r").unwrap();
        assert!(read.has(Capability::Read));
        assert!(!read.has(Capability::WriteState));
        let propose = parse_principal("propose:writer:secret-w").unwrap();
        assert!(propose.has(Capability::WriteState));
        assert!(!propose.has(Capability::Approve));
        let approve = parse_principal("approve:approver:secret-a").unwrap();
        assert!(approve.has(Capability::Approve));
        assert!(!approve.has(Capability::Execute));
        let execute = parse_principal("execute:runner:secret-e").unwrap();
        assert!(execute.has(Capability::Execute));
        assert!(!execute.has(Capability::Approve));
        assert!(!execute.has(Capability::HandleSecret));
        let admin = parse_principal("admin:root:secret-x").unwrap();
        assert!(admin.has(Capability::HandleSecret));
        assert!(admin.has(Capability::Admin));
    }

    #[test]
    fn scopes_parse_projects_and_handles() {
        let principal =
            parse_principal("read:reader:secret-r@project.one,project.two,ws.ws1234").unwrap();
        assert_eq!(principal.projects, vec!["project.one", "project.two"]);
        assert_eq!(principal.handles, vec!["ws.ws1234"]);
        assert!(principal.permits_project(Some("project.one")));
        assert!(!principal.permits_project(Some("project.other")));
        assert!(!principal.permits_project(None));
        assert!(principal.permits_handle(Some("ws.ws1234")));
        assert!(!principal.permits_handle(Some("ws.other")));
    }

    #[test]
    fn path_patterns_capture_variables() {
        let captures = match_path("/v1/projects/{project_id}", "/v1/projects/project.demo").unwrap();
        assert_eq!(capture(&captures, "project_id").as_deref(), Some("project.demo"));
        assert!(match_path("/v1/status", "/v1/status").is_some());
        assert!(match_path("/v1/status", "/v1/status/extra").is_none());
    }

    #[test]
    fn duplicate_secrets_are_rejected() {
        let error = Authority::from_args(
            false,
            None,
            &[
                "read:a:same".to_string(),
                "approve:b:same".to_string(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("reuses a secret"), "{error}");
    }

    #[test]
    fn two_principals_enforce_separation() {
        let authority = Authority::from_args(
            false,
            None,
            &["approve:a:secret-a".to_string(), "execute:b:secret-b".to_string()],
        )
        .unwrap();
        assert!(authority.separation_enforced());
        let single = Authority::from_args(false, Some("only".to_string()), &[]).unwrap();
        assert!(!single.separation_enforced());
    }

    #[test]
    fn capability_and_scope_are_enforced() {
        let authority = Authority::from_args(
            false,
            None,
            &["read:reader:secret-r@project.one".to_string()],
        )
        .unwrap();
        let reader = authority.authenticate(Some("secret-r")).unwrap();
        assert!(authority
            .authorize_route(reader, "GET", "/v1/status", "project_id=project.one", None)
            .is_ok());
        assert!(authority
            .authorize_route(reader, "GET", "/v1/status", "project_id=project.two", None)
            .is_err());
        assert!(authority
            .authorize_route(reader, "GET", "/v1/status", "", None)
            .is_err());
        assert!(authority
            .authorize_route(reader, "GET", "/v1/events", "", None)
            .is_err());
        assert!(authority
            .authorize_route(reader, "POST", "/v1/changesets/x/approve", "", None)
            .is_err());
    }

}

pub(crate) async fn auth(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Response {
    // A local HTTP service is not a browser security boundary by itself. Only
    // loopback Host values are accepted, and browser requests carrying any
    // Origin are rejected so a third-party page cannot use a DNS-rebinding or
    // form-post path against the API.
    let host_ok = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(host_is_loopback)
        .unwrap_or(false);
    if !host_ok {
        return ApiError::core(
            CoreError::Unsupported("permission_denied: Host must be loopback".into()),
            "host",
        )
        .into_response();
    }
    if request.headers().contains_key(header::ORIGIN) {
        return ApiError::core(
            CoreError::Unsupported(
                "permission_denied: browser Origin requests are not allowed; use the trusted local client"
                    .into(),
            ),
            "origin",
        )
        .into_response();
    }
    if request.uri().path() == "/v1/health" {
        return next.run(request).await;
    }
    let started = std::time::Instant::now();
    let method = request.method().as_str().to_string();
    let path = request.uri().path().to_string();
    let query = request.uri().query().unwrap_or_default().to_string();
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let Some(principal) = state.authority.authenticate(supplied) else {
        return ApiError::core(
            CoreError::Unsupported("permission_denied: missing or invalid bearer token".into()),
            "auth",
        )
        .into_response();
    };
    let principal = principal.clone();

    // Scope checks need project_id/workspace_handle. They are visible in the
    // path or query for GETs, and in the JSON body for writes; only the latter
    // is buffered, under the same 16 MiB limit as the rest of the API.
    let mut request = request;
    let body = if Authority::needs_body(&method, &path) {
        let (parts, raw) = request.into_parts();
        let bytes = match axum::body::to_bytes(raw, MAX_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => {
                return ApiError::core(
                    CoreError::invalid("request body could not be read for authorization"),
                    "auth",
                )
                .into_response()
            }
        };
        let value = serde_json::from_slice::<Value>(&bytes).ok();
        request = Request::from_parts(parts, Body::from(bytes));
        value
    } else {
        None
    };
    if let Err(message) =
        state
            .authority
            .authorize_route(&principal, &method, &path, &query, body.as_ref())
    {
        return ApiError::core(CoreError::Unsupported(message), "auth").into_response();
    }
    request.extensions_mut().insert(principal.clone());
    let project_id = body
        .as_ref()
        .and_then(|value| value["project_id"].as_str().map(str::to_string))
        .or_else(|| {
            query.split('&').find_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                (key == "project_id" && !value.is_empty()).then(|| value.to_string())
            })
        });
    let response = next.run(request).await;
    record_access(
        &state,
        &principal,
        &method,
        &path,
        project_id.as_deref(),
        response.status().as_u16(),
        started.elapsed().as_millis() as u64,
    );
    response
}

fn record_access(
    state: &ApiState,
    principal: &Principal,
    method: &str,
    path: &str,
    project_id: Option<&str>,
    status: u16,
    duration_ms: u64,
) {
    let Ok(mut store) = state.store.lock() else {
        warn_audit_once(state);
        return;
    };
    if store
        .record_access(
            &principal.id,
            &principal.name,
            method,
            path,
            project_id,
            status,
            duration_ms,
        )
        .is_err()
    {
        warn_audit_once(state);
    }
}

fn warn_audit_once(state: &ApiState) {
    if !state.audit_failure_reported.swap(true, Ordering::Relaxed) {
        eprintln!("warning: access audit could not be written; further failures are suppressed");
    }
}

/// Write/execution routes resolve a handle from the ledger, which survives a
/// restart. By default the handle must also be in the live `--allow-workspace`
/// set; `--allow-persisted-workspaces` restores the old restart behaviour.
pub(crate) fn require_live_workspace(state: &ApiState, body: &Value) -> Result<(), ApiError> {
    if state.allow_persisted_workspaces {
        return Ok(());
    }
    let Some(handle) = body["workspace_handle"].as_str() else {
        return Ok(());
    };
    if state.workspaces.contains_key(handle) {
        return Ok(());
    }
    Err(ApiError::core(
        CoreError::Unsupported(format!(
            "permission_denied: workspace handle {handle} is not in the current --allow-workspace set; pass --allow-persisted-workspaces to allow a handle registered in an earlier server lifetime"
        )),
        "workspace",
    ))
}
