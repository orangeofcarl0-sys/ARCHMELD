// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Stored execution grants for scenarios and contract verification.
//!
//! A grant names one project, one kind, one workspace handle and optionally one
//! snapshot. It has an explicit lifetime policy and can be revoked; revocation
//! also persists cancellation requests for active runs bound to the grant.
//! The caller no longer asserts `granted=true`; the server and CLI resolve the
//! grant from the ledger.

use crate::error::{CoreError, Result};
use crate::hash;
use crate::store::{now_unix, validate, ExecutionGrantRow, Store};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const GRANT_KINDS: [&str; 2] = ["scenario", "verification"];
pub const SCENARIO_DEFAULT_TTL_SECONDS: i64 = 60 * 60;
pub const SCENARIO_MAX_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;
pub const VERIFICATION_DEFAULT_TTL_SECONDS: i64 = 24 * 60 * 60;
pub const VERIFICATION_MAX_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;

#[derive(Debug)]
pub struct GrantCheck {
    pub grant_id: String,
    pub reason: String,
    pub issued_by: String,
    pub expires_at: Option<i64>,
}

struct ResolvedGrantLifetime {
    expires_at: Option<i64>,
    source: &'static str,
    exception: Option<String>,
}

fn require_kind(value: &str) -> Result<()> {
    if GRANT_KINDS.contains(&value) {
        Ok(())
    } else {
        Err(CoreError::invalid(format!(
            "grant kind {value} must be one of scenario, verification"
        )))
    }
}

fn grant_ttl_bounds(kind: &str) -> (i64, i64) {
    if kind == "scenario" {
        (SCENARIO_DEFAULT_TTL_SECONDS, SCENARIO_MAX_TTL_SECONDS)
    } else {
        (
            VERIFICATION_DEFAULT_TTL_SECONDS,
            VERIFICATION_MAX_TTL_SECONDS,
        )
    }
}

fn resolve_grant_lifetime(
    raw: &Value,
    kind: &str,
    now: i64,
    admin_override: bool,
) -> Result<ResolvedGrantLifetime> {
    let explicit_at = match raw.get("expires_at") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_i64()
                .ok_or_else(|| CoreError::invalid("expires_at must be integer Unix seconds"))?,
        ),
    };
    let explicit_in = match raw.get("expires_in_seconds") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let seconds = value.as_i64().ok_or_else(|| {
                CoreError::invalid("expires_in_seconds must be a positive integer")
            })?;
            if seconds <= 0 {
                return Err(CoreError::invalid("expires_in_seconds must be positive"));
            }
            Some(seconds)
        }
    };
    let no_expiry = match raw.get("no_expiry") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(CoreError::invalid("no_expiry must be a boolean")),
    };
    if no_expiry && (explicit_at.is_some() || explicit_in.is_some()) {
        return Err(CoreError::invalid(
            "no_expiry cannot be combined with expires_at or expires_in_seconds",
        ));
    }
    if explicit_at.is_some() && explicit_in.is_some() {
        return Err(CoreError::invalid(
            "expires_at and expires_in_seconds cannot both be provided",
        ));
    }
    let (default_ttl, max_ttl) = grant_ttl_bounds(kind);
    if no_expiry {
        if !admin_override {
            return Err(CoreError::Unsupported(format!(
                "permission_denied: grant_policy: no_expiry {kind} grant requires an admin principal"
            )));
        }
        return Ok(ResolvedGrantLifetime {
            expires_at: None,
            source: "admin_no_expiry",
            exception: Some(format!("no_expiry {kind} grant requires admin")),
        });
    }
    let requested = match (explicit_at, explicit_in) {
        (Some(value), _) => Some(value),
        (None, Some(seconds)) => Some(now.saturating_add(seconds)),
        (None, None) => None,
    };
    match requested {
        None => Ok(ResolvedGrantLifetime {
            expires_at: Some(now.saturating_add(default_ttl)),
            source: "default",
            exception: None,
        }),
        Some(expires_at) => {
            if expires_at <= now {
                return Err(CoreError::invalid("grant expires_at is in the past"));
            }
            if expires_at > now.saturating_add(max_ttl) {
                if !admin_override {
                    return Err(CoreError::Unsupported(format!(
                        "permission_denied: grant_ttl_exceeded: {kind} grant expiry exceeds the maximum of {max_ttl} seconds; an admin override is required"
                    )));
                }
                return Ok(ResolvedGrantLifetime {
                    expires_at: Some(expires_at),
                    source: "admin_override",
                    exception: Some(format!(
                        "expires_at exceeds the {kind} maximum of {max_ttl} seconds"
                    )),
                });
            }
            Ok(ResolvedGrantLifetime {
                expires_at: Some(expires_at),
                source: "explicit",
                exception: None,
            })
        }
    }
}

fn grant_json(row: &ExecutionGrantRow) -> Value {
    let now = now_unix();
    let state = if row.revoked_at.is_some() {
        "revoked"
    } else if row.expires_at.is_some_and(|expires_at| expires_at <= now) {
        "expired"
    } else {
        "active"
    };
    json!({
        "project_id": row.project_id,
        "grant_id": row.grant_id,
        "kind": row.kind,
        "workspace_handle": row.workspace_handle,
        "snapshot_id": row.snapshot_id,
        "issued_by": row.issued_by,
        "reason": row.reason,
        "created_at": row.created_at,
        "expires_at": row.expires_at,
        "expires_source": row.expires_source,
        "policy_exception": row.policy_exception,
        "renewed_from": row.renewed_from,
        "expired": state == "expired",
        "state": state,
        "revoked_at": row.revoked_at,
    })
}

/// Issue a grant without admin-only policy overrides.
pub fn issue_grant(store: &mut Store, raw: &Value, issued_by: &str) -> Result<Value> {
    issue_grant_with_policy(store, raw, issued_by, false)
}

/// Issue a grant. `issued_by` is the authenticated principal; clients cannot
/// choose it. `admin_override` enables admin-only lifetime policy exceptions
/// (no-expiry grants and extensions beyond the normal maximum).
pub fn issue_grant_with_policy(
    store: &mut Store,
    raw: &Value,
    issued_by: &str,
    admin_override: bool,
) -> Result<Value> {
    let project_id = raw["project_id"]
        .as_str()
        .ok_or_else(|| CoreError::invalid("project_id is required"))?;
    validate::require_id("project_id", project_id)?;
    let kind = raw["kind"]
        .as_str()
        .ok_or_else(|| CoreError::invalid("kind is required"))?;
    require_kind(kind)?;
    let workspace_handle = raw["workspace_handle"]
        .as_str()
        .ok_or_else(|| CoreError::invalid("workspace_handle is required"))?;
    validate::require_id("workspace_handle", workspace_handle)?;
    let reason = raw["reason"]
        .as_str()
        .ok_or_else(|| CoreError::invalid("reason is required"))?;
    validate::require_non_empty("reason", reason)?;
    let snapshot_id = raw["snapshot_id"].as_str();
    if let Some(snapshot_id) = snapshot_id {
        validate::require_id("snapshot_id", snapshot_id)?;
    }
    let idempotency_key = raw["idempotency_key"]
        .as_str()
        .ok_or_else(|| CoreError::invalid("idempotency_key is required"))?;
    validate::require_id("idempotency_key", idempotency_key)?;
    let now = now_unix();
    let lifetime = resolve_grant_lifetime(raw, kind, now, admin_override)?;
    let renewed_from = match raw.get("renewed_from") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let old_id = value
                .as_str()
                .ok_or_else(|| CoreError::invalid("renewed_from must be a grant id string"))?;
            validate::require_id("renewed_from", old_id)?;
            let old = store.execution_grant(project_id, old_id)?.ok_or_else(|| {
                CoreError::invalid(format!(
                    "renewed_from grant {old_id} not found in project {project_id}"
                ))
            })?;
            if old.kind != kind
                || old.workspace_handle.as_str() != workspace_handle
                || old.snapshot_id.as_deref() != snapshot_id
            {
                return Err(CoreError::conflict(
                    "grant renewal must keep the original kind, workspace handle and snapshot scope",
                ));
            }
            Some(old_id.to_string())
        }
    };
    let grant_id = match raw["grant_id"].as_str() {
        Some(grant_id) => {
            validate::require_id("grant_id", grant_id)?;
            grant_id.to_string()
        }
        None => format!(
            "grant.{}.{}",
            now,
            hash::short_bytes(
                format!("{project_id}:{kind}:{workspace_handle}:{idempotency_key}").as_bytes(),
                8,
            )
        ),
    };
    let digest = hash::digest_value(raw)
        .map_err(|error| CoreError::invalid(format!("grant request: {error}")))?;
    if let Some((recorded, _, result)) =
        store.idempotency_get(project_id, "issueExecutionGrant", idempotency_key)?
    {
        if recorded != digest {
            return Err(CoreError::conflict(
                "scope_conflict: idempotency_key was used with a different grant",
            ));
        }
        return serde_json::from_str(&result)
            .map_err(|error| CoreError::Storage(format!("stored grant corrupt: {error}")));
    }
    if store.execution_grant(project_id, &grant_id)?.is_some() {
        return Err(CoreError::conflict(format!(
            "grant {grant_id} already exists"
        )));
    }
    let scope = json!({
        "version": "1.0",
        "project_id": project_id,
        "grant_id": grant_id,
        "kind": kind,
        "workspace_handle": workspace_handle,
        "snapshot_id": snapshot_id,
    });
    let scope_json = hash::canonical_json(&scope)
        .map_err(|error| CoreError::invalid(format!("grant scope: {error}")))?;
    let row = ExecutionGrantRow {
        project_id: project_id.to_string(),
        grant_id: grant_id.clone(),
        kind: kind.to_string(),
        workspace_handle: workspace_handle.to_string(),
        snapshot_id: snapshot_id.map(str::to_string),
        issued_by: issued_by.to_string(),
        reason: reason.to_string(),
        created_at: now,
        expires_at: lifetime.expires_at,
        revoked_at: None,
        expires_source: lifetime.source.to_string(),
        policy_exception: lifetime.exception.clone(),
        renewed_from: renewed_from.clone(),
    };
    store.insert_execution_grant(&row, &scope_json)?;
    let mut result = grant_json(&row);
    result["scope_digest"] = json!(hash::digest_value(&scope)
        .map_err(|error| CoreError::invalid(format!("grant scope: {error}")))?);
    let encoded = serde_json::to_string(&result)
        .map_err(|error| CoreError::Storage(format!("grant encode: {error}")))?;
    store.idempotency_put_raw(
        project_id,
        "issueExecutionGrant",
        idempotency_key,
        &digest,
        200,
        &encoded,
    )?;
    Ok(result)
}

pub fn list_grants(store: &Store, project_id: Option<&str>, limit: usize) -> Result<Value> {
    if let Some(project_id) = project_id {
        validate::require_id("project_id", project_id)?;
    }
    let limit = limit.clamp(1, 200);
    let entries: Vec<Value> = store
        .execution_grants(project_id, limit)?
        .iter()
        .map(grant_json)
        .collect();
    Ok(json!({
        "schema_version": "1.0",
        "count": entries.len(),
        "limit": limit,
        "truncated": entries.len() == limit,
        "grants": entries,
    }))
}

pub fn revoke_grant(
    store: &mut Store,
    project_id: &str,
    grant_id: &str,
    actor: &str,
) -> Result<Value> {
    validate::require_id("project_id", project_id)?;
    validate::require_id("grant_id", grant_id)?;
    validate::require_non_empty("actor", actor)?;
    let now = now_unix();
    let changed = store.revoke_execution_grant(project_id, grant_id, now)?;
    let row = store
        .execution_grant(project_id, grant_id)?
        .ok_or_else(|| CoreError::not_found(format!("grant {grant_id} not found")))?;
    let affected = store.mark_grant_runs_cancelled(project_id, grant_id, now)?;
    let affected_runs: Vec<Value> = affected.iter().map(|run| run.to_json()).collect();
    Ok(json!({
        "project_id": project_id,
        "grant_id": grant_id,
        "kind": row.kind,
        "state": "revoked",
        "changed": changed > 0,
        "revoked_at": row.revoked_at,
        "revoked_by": actor,
        "affected_runs": affected_runs,
        "cancelled_count": affected.len(),
    }))
}

/// Resolve a grant and reject a missing, expired, revoked or mismatched one.
pub fn check_grant(
    store: &Store,
    project_id: &str,
    grant_id: &str,
    kind: &str,
    workspace_handle: &str,
    snapshot_id: Option<&str>,
) -> Result<GrantCheck> {
    require_kind(kind)?;
    let Some(row) = store.execution_grant(project_id, grant_id)? else {
        return Err(CoreError::unsupported(format!(
            "permission_denied: grant_not_found: {grant_id} is not issued for {project_id}"
        )));
    };
    let deny = |why: &str| {
        Err(CoreError::unsupported(format!(
            "permission_denied: grant_rejected: {grant_id} {why}"
        )))
    };
    if row.kind != kind {
        return deny(&format!("is for {}, not {kind}", row.kind));
    }
    if row.workspace_handle != workspace_handle {
        return deny("does not cover this workspace handle");
    }
    if let Some(stored_snapshot) = &row.snapshot_id {
        if Some(stored_snapshot.as_str()) != snapshot_id {
            return deny("does not cover this snapshot");
        }
    }
    if row.revoked_at.is_some() {
        return deny("is revoked");
    }
    if let Some(expires_at) = row.expires_at {
        if expires_at <= now_unix() {
            return deny("is expired");
        }
    }
    Ok(GrantCheck {
        grant_id: grant_id.to_string(),
        reason: row.reason,
        issued_by: row.issued_by,
        expires_at: row.expires_at,
    })
}

/// Background watcher that mirrors persistent cancellation requests (and grant
/// revocation) from the ledger into an in-process cancellation flag. Runners in
/// any process share the same SQLite ledger; the watcher stops on drop.
pub struct CancelWatcher {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl CancelWatcher {
    pub fn spawn(
        state_root: &Path,
        project_id: &str,
        kind: &str,
        run_id: &str,
        flag: Arc<AtomicBool>,
    ) -> Self {
        let database = state_root.join("state.sqlite3");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let project_id = project_id.to_string();
        let kind = kind.to_string();
        let run_id = run_id.to_string();
        let handle = std::thread::spawn(move || {
            if !database.is_file() {
                return;
            }
            let Ok(conn) = rusqlite::Connection::open(&database) else {
                return;
            };
            let _ = conn.busy_timeout(Duration::from_millis(100));
            let sql = if kind == "verification" {
                "SELECT CASE WHEN r.cancel_requested_at IS NOT NULL OR g.revoked_at IS NOT NULL
                              THEN 1 ELSE 0 END
                 FROM verification_runs r
                 LEFT JOIN execution_grants g
                   ON g.project_id=r.project_id AND g.grant_id=r.grant_id
                 WHERE r.project_id=?1 AND r.verification_id=?2"
            } else {
                "SELECT CASE WHEN r.cancel_requested_at IS NOT NULL OR g.revoked_at IS NOT NULL
                              THEN 1 ELSE 0 END
                 FROM scenario_runs r
                 LEFT JOIN execution_grants g
                   ON g.project_id=r.project_id AND g.grant_id=r.grant_id
                 WHERE r.project_id=?1 AND r.run_id=?2"
            };
            while !stop_thread.load(Ordering::SeqCst) {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(value) = conn.query_row(
                    sql,
                    (project_id.as_str(), run_id.as_str()),
                    |row| row.get::<_, i64>(0),
                ) {
                    if value != 0 {
                        flag.store(true, Ordering::SeqCst);
                        break;
                    }
                }
                for _ in 0..4 {
                    if stop_thread.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        });
        CancelWatcher {
            stop,
            handle: Some(handle),
        }
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    pub fn stop(mut self) {
        self.shutdown();
    }
}

impl Drop for CancelWatcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}
