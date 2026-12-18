// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Declarative storage policy, derived-cache eviction and audit-export TTLs.

use crate::error::{CoreError, Result};
use crate::store::Store;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub const KEY_WORKING_COPY_TTL_DAYS: &str = "working_copy_ttl_days";
pub const KEY_AUDIT_EXPORT_TTL_DAYS: &str = "audit_export_ttl_days";
pub const KEY_HELPER_CACHE_MAX_BYTES: &str = "helper_cache_max_bytes";
pub const KEY_CHUNK_CACHE_MAX_BYTES: &str = "chunk_cache_max_bytes";
pub const KEY_MAX_STATE_BYTES: &str = "max_state_bytes";
pub const KEY_MAX_WORKING_COPY_BYTES: &str = "max_working_copy_bytes";

pub const DEFAULT_WORKING_COPY_TTL_DAYS: i64 = 7;
pub const DEFAULT_AUDIT_EXPORT_TTL_DAYS: i64 = 365;
pub const DEFAULT_HELPER_CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;
pub const DEFAULT_CHUNK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoragePolicy {
    pub working_copy_ttl_days: i64,
    pub audit_export_ttl_days: i64,
    pub helper_cache_max_bytes: u64,
    pub chunk_cache_max_bytes: u64,
    pub max_state_bytes: u64,
    pub max_working_copy_bytes: u64,
}

impl Default for StoragePolicy {
    fn default() -> Self {
        Self {
            working_copy_ttl_days: DEFAULT_WORKING_COPY_TTL_DAYS,
            audit_export_ttl_days: DEFAULT_AUDIT_EXPORT_TTL_DAYS,
            helper_cache_max_bytes: DEFAULT_HELPER_CACHE_MAX_BYTES,
            chunk_cache_max_bytes: DEFAULT_CHUNK_CACHE_MAX_BYTES,
            max_state_bytes: 0,
            max_working_copy_bytes: 0,
        }
    }
}

impl StoragePolicy {
    pub fn to_json(&self) -> Value {
        json!({
            KEY_WORKING_COPY_TTL_DAYS: self.working_copy_ttl_days,
            KEY_AUDIT_EXPORT_TTL_DAYS: self.audit_export_ttl_days,
            KEY_HELPER_CACHE_MAX_BYTES: self.helper_cache_max_bytes,
            KEY_CHUNK_CACHE_MAX_BYTES: self.chunk_cache_max_bytes,
            KEY_MAX_STATE_BYTES: self.max_state_bytes,
            KEY_MAX_WORKING_COPY_BYTES: self.max_working_copy_bytes,
        })
    }

    pub fn apply_value(&mut self, key: &str, value: &Value) -> Result<()> {
        let integer = |min: i64, max: i64| -> Result<i64> {
            value
                .as_i64()
                .filter(|item| (*item >= min) && (*item <= max))
                .ok_or_else(|| {
                    CoreError::invalid(format!(
                        "{key} must be an integer in {min}..={max}"
                    ))
                })
        };
        let bytes = || -> Result<u64> {
            value
                .as_u64()
                .ok_or_else(|| CoreError::invalid(format!("{key} must be a non-negative integer")))
        };
        match key {
            KEY_WORKING_COPY_TTL_DAYS => self.working_copy_ttl_days = integer(1, 3650)?,
            KEY_AUDIT_EXPORT_TTL_DAYS => self.audit_export_ttl_days = integer(1, 3650)?,
            KEY_HELPER_CACHE_MAX_BYTES => self.helper_cache_max_bytes = bytes()?,
            KEY_CHUNK_CACHE_MAX_BYTES => self.chunk_cache_max_bytes = bytes()?,
            KEY_MAX_STATE_BYTES => self.max_state_bytes = bytes()?,
            KEY_MAX_WORKING_COPY_BYTES => self.max_working_copy_bytes = bytes()?,
            other => {
                return Err(CoreError::invalid(format!(
                    "unknown storage policy key {other}"
                )))
            }
        }
        Ok(())
    }
}

pub const POLICY_KEYS: &[&str] = &[
    KEY_WORKING_COPY_TTL_DAYS,
    KEY_AUDIT_EXPORT_TTL_DAYS,
    KEY_HELPER_CACHE_MAX_BYTES,
    KEY_CHUNK_CACHE_MAX_BYTES,
    KEY_MAX_STATE_BYTES,
    KEY_MAX_WORKING_COPY_BYTES,
];

pub fn scope_for_project(project_id: Option<&str>) -> String {
    match project_id {
        Some(project) => format!("project:{project}"),
        None => "global".to_string(),
    }
}

pub fn effective_policy(store: &Store, project_id: Option<&str>) -> Result<StoragePolicy> {
    let mut policy = StoragePolicy::default();
    let mut scopes = vec!["global".to_string()];
    if let Some(project) = project_id {
        scopes.push(scope_for_project(Some(project)));
    }
    for scope in scopes {
        for (key, value) in store.storage_policy_values(&scope)? {
            policy.apply_value(&key, &value)?;
        }
    }
    Ok(policy)
}

pub fn policy_report(store: &Store, project_id: Option<&str>) -> Result<Value> {
    let policy = effective_policy(store, project_id)?;
    let project_overrides = match project_id {
        Some(project) => Value::Object(
            store
                .storage_policy_values(&scope_for_project(Some(project)))?
                .into_iter()
                .collect(),
        ),
        None => json!({}),
    };
    Ok(json!({
        "scope": scope_for_project(project_id),
        "effective": policy.to_json(),
        "defaults": StoragePolicy::default().to_json(),
        "global_overrides": Value::Object(
            store
                .storage_policy_values("global")?
                .into_iter()
                .collect(),
        ),
        "project_overrides": project_overrides,
        "known_keys": POLICY_KEYS,
    }))
}

pub fn update_policy(
    store: &mut Store,
    project_id: Option<&str>,
    updates: &[(String, Value)],
    dry_run: bool,
) -> Result<Value> {
    let scope = scope_for_project(project_id);
    let mut preview = effective_policy(store, project_id)?;
    for (key, value) in updates {
        preview.apply_value(key, value)?;
    }
    let current = policy_report(store, project_id)?;
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "scope": scope,
            "proposed": preview.to_json(),
            "current": current,
            "note": "run with --apply to persist this policy",
        }));
    }
    for (key, value) in updates {
        store.set_storage_policy_value(&scope, key, value)?;
    }
    Ok(json!({
        "dry_run": false,
        "scope": scope,
        "effective": effective_policy(store, project_id)?.to_json(),
        "updated": updates
            .iter()
            .map(|(key, value)| json!({"key": key, "value": value}))
            .collect::<Vec<_>>(),
    }))
}

fn state_used_bytes(store: &Store) -> Result<u64> {
    let stats = store.storage_stats()?;
    let mut total = stats["unclassified_bytes"].as_u64().unwrap_or(0);
    if let Some(components) = stats["component_bytes"].as_object() {
        for value in components.values() {
            total += value.as_u64().unwrap_or(0);
        }
    }
    Ok(total)
}

/// Enforce the optional hard state-size budget before a large producer write.
/// A zero budget disables the check; callers get `resource_exhausted` with a
/// maintenance hint instead of silently growing beyond the configured cap.
pub fn ensure_state_budget(store: &Store, additional_bytes: u64) -> Result<()> {
    let policy = effective_policy(store, None)?;
    if policy.max_state_bytes == 0 {
        return Ok(());
    }
    let used = state_used_bytes(store)?;
    if used.saturating_add(additional_bytes) > policy.max_state_bytes {
        return Err(CoreError::Storage(format!(
            "resource_exhausted: state budget {} bytes exceeded (used {used}, additional {additional_bytes}); run `archmeld storage maintain --apply` or raise the policy",
            policy.max_state_bytes
        )));
    }
    Ok(())
}

fn path_bytes(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total += path_bytes(&entry.path());
        }
    }
    total
}

/// Remove rebuildable helper parse caches if they exceed the configured cap.
pub fn evict_helper_cache(
    store: &mut Store,
    policy: &StoragePolicy,
    dry_run: bool,
) -> Result<Value> {
    let graph_bytes = path_bytes(&store.root().join("index-graph"));
    let codegraph_bytes = path_bytes(&store.root().join("codegraph"));
    let total = graph_bytes + codegraph_bytes;
    if total <= policy.helper_cache_max_bytes {
        return Ok(json!({
            "dry_run": dry_run,
            "bytes_before": total,
            "bytes_after": total,
            "limit_bytes": policy.helper_cache_max_bytes,
            "evicted": false,
        }));
    }
    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "bytes_before": total,
            "bytes_after": 0,
            "limit_bytes": policy.helper_cache_max_bytes,
            "evicted": false,
            "candidate_bytes": total,
        }));
    }
    let cleared = crate::storage::clear_index_caches(store, false)?;
    Ok(json!({
        "dry_run": false,
        "bytes_before": total,
        "bytes_after": 0,
        "limit_bytes": policy.helper_cache_max_bytes,
        "evicted": true,
        "cleared": cleared,
    }))
}

/// Expire generated audit export files by age under `<state>/exports/audit`.
pub fn cleanup_audit_exports(
    store: &Store,
    policy: &StoragePolicy,
    now: i64,
    dry_run: bool,
) -> Result<Value> {
    let root = store.root().join("exports").join("audit");
    let cutoff = now - policy.audit_export_ttl_days * 86_400;
    if !root.is_dir() {
        return Ok(json!({
            "dry_run": dry_run,
            "cutoff_at": cutoff,
            "candidate_count": 0,
            "deleted_count": 0,
            "freed_bytes": 0,
        }));
    }
    let mut candidates = Vec::new();
    let mut deleted = 0usize;
    let mut freed = 0u64;
    let canonical_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    if let Ok(entries) = fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(i64::MAX);
            if modified > cutoff {
                continue;
            }
            if !path.starts_with(&root)
                || fs::canonicalize(&path)
                    .map(|real| !real.starts_with(&canonical_root))
                    .unwrap_or(true)
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".ndjson") || name.ends_with(".sha256")) {
                continue;
            }
            candidates.push(json!({
                "path": path.to_string_lossy(),
                "bytes": metadata.len(),
                "modified_at": modified,
            }));
            if !dry_run {
                match fs::remove_file(&path) {
                    Ok(()) => {
                        deleted += 1;
                        freed += metadata.len();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
    Ok(json!({
        "dry_run": dry_run,
        "cutoff_at": cutoff,
        "candidate_count": candidates.len(),
        "deleted_count": deleted,
        "freed_bytes": freed,
        "candidates": candidates,
    }))
}

/// Run registered lifecycle maintenance: expired working copies, over-budget
/// helper caches, aged audit exports, unreferenced CAS sweep and page reclaim.
pub fn maintain_storage(store: &mut Store, request: &Value, dry_run: bool) -> Result<Value> {
    let project_id = request.get("project_id").and_then(Value::as_str);
    let policy = effective_policy(store, project_id)?;
    let now = crate::store::now_unix();
    let working_copies = store.cleanup_working_copies(now, dry_run)?;
    let helper_cache = evict_helper_cache(store, &policy, dry_run)?;
    let audit_exports = cleanup_audit_exports(store, &policy, now, dry_run)?;
    let older_than_hours = request
        .get("older_than_hours")
        .and_then(Value::as_i64)
        .unwrap_or(24)
        .max(0);
    let skip_gc = request
        .get("skip_gc")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let gc = if skip_gc {
        json!({"skipped": true})
    } else {
        let grace = older_than_hours.saturating_mul(3_600);
        crate::drift::gc_with_options(
            store,
            crate::drift::GcOptions {
                dry_run,
                grace_seconds: grace,
            },
        )?
    };
    let mut deleted_total = working_copies["deleted_count"].as_i64().unwrap_or(0);
    deleted_total += audit_exports["deleted_count"].as_i64().unwrap_or(0);
    deleted_total += gc["deleted_count"].as_i64().unwrap_or(0);
    let mut freed_bytes = working_copies["freed_bytes"].as_i64().unwrap_or(0)
        + audit_exports["freed_bytes"].as_i64().unwrap_or(0)
        + gc["freed_bytes"].as_i64().unwrap_or(0);
    if helper_cache["evicted"].as_bool() == Some(true) {
        freed_bytes += helper_cache["bytes_before"].as_i64().unwrap_or(0);
    }
    if !dry_run {
        let _ = store.checkpoint(true);
        let _ = store.reclaim_free_pages();
    }
    let summary = json!({
        "policy": policy.to_json(),
        "older_than_hours": older_than_hours,
        "working_copies": {
            "candidate_count": working_copies["candidate_count"],
            "deleted_count": working_copies["deleted_count"],
            "freed_bytes": working_copies["freed_bytes"],
        },
        "helper_cache": helper_cache,
        "audit_exports": {
            "candidate_count": audit_exports["candidate_count"],
            "deleted_count": audit_exports["deleted_count"],
            "freed_bytes": audit_exports["freed_bytes"],
        },
        "gc": if skip_gc { json!({"skipped": true}) } else {
            json!({
                "deleted_count": gc["deleted_count"],
                "freed_bytes": gc["freed_bytes"],
                "skipped_recent": gc["skipped_recent"],
            })
        },
    });
    let run_id = if dry_run {
        Value::Null
    } else {
        json!(crate::storage::record_storage_run(
            store,
            "maintain",
            project_id,
            false,
            deleted_total,
            freed_bytes,
            &summary,
        )?)
    };
    Ok(json!({
        "dry_run": dry_run,
        "project_id": project_id,
        "deleted_count": deleted_total,
        "freed_bytes": freed_bytes,
        "categories": {
            "working_copies": working_copies,
            "helper_cache": helper_cache,
            "audit_exports": audit_exports,
            "gc": gc,
        },
        "policy": policy.to_json(),
        "storage_run_id": run_id,
    }))
}
