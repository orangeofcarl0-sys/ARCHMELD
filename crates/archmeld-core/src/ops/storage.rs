// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Operator storage report, maintenance, GC, retention and lifecycle cleanup.
//! Mutating commands dry-run unless `--apply` and record `storage_runs`.

use crate::error::{CoreError, Result};
use crate::events;
use crate::hash;
use crate::store::{now_unix, Store};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FREELIST_THRESHOLD: f64 = 0.20;
const WARN_WAL_BYTES: u64 = 256 * 1024 * 1024;
const WARN_STATE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const WARN_FREE_BYTES: u64 = 1024 * 1024 * 1024;
const CRITICAL_FREE_BYTES: u64 = 128 * 1024 * 1024;
const WARN_UNREFERENCED_BYTES: u64 = 64 * 1024 * 1024;
static STORAGE_RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Process-level maintenance lock for destructive apply commands.
pub struct MaintenanceLock {
    path: PathBuf,
}

impl MaintenanceLock {
    pub fn acquire(state_root: &Path) -> Result<Self> {
        let path = state_root.join(".maintenance.lock");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                writeln!(file, "pid={}", std::process::id())?;
                writeln!(file, "created_at={}", now_unix())?;
                Ok(Self { path })
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let detail = fs::read_to_string(&path).unwrap_or_default();
                Err(CoreError::Storage(format!(
                    "maintenance lock {} is already held: {}",
                    path.display(),
                    detail.trim()
                )))
            }
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for MaintenanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Destructive maintenance must never create an empty ledger by typo.
pub fn require_existing_state(state_root: &Path) -> Result<()> {
    if !state_root.join("state.sqlite3").is_file() {
        return Err(CoreError::not_found(format!(
            "state {} has no state.sqlite3; refusing to create a new ledger for destructive maintenance",
            state_root.display()
        )));
    }
    Ok(())
}

pub fn maintenance_lock_status(state_root: &Path) -> Value {
    let path = state_root.join(".maintenance.lock");
    match fs::read_to_string(&path) {
        Ok(detail) => json!({
            "present": true,
            "path": path.to_string_lossy(),
            "detail": detail.trim(),
        }),
        Err(_) => json!({
            "present": false,
            "path": path.to_string_lossy(),
        }),
    }
}

pub fn storage_status(store: &Store) -> Result<Value> {
    let mut stats = store.storage_stats()?;
    let pages = stats["page_count"].as_i64().unwrap_or(0);
    let free = stats["freelist_count"].as_i64().unwrap_or(0);
    stats["freelist_ratio"] = json!(if pages > 0 {
        free as f64 / pages as f64
    } else {
        0.0
    });
    stats["row_counts"] = store.maintenance_row_counts()?;
    let (oldest_audit, oldest_runtime) = store.maintenance_oldest()?;
    stats["oldest_access_audit_at"] = json!(oldest_audit);
    stats["oldest_runtime_run_at"] = json!(oldest_runtime);
    stats["maintenance_lock"] = maintenance_lock_status(store.state_root());
    stats["recent_storage_runs"] = json!(store.recent_storage_runs(10)?);
    stats["working_copies"] = store.working_copy_summary()?;
    stats["artifact_kinds"] = store.artifact_kind_counts()?;
    stats["graph_chunk_cache"] = store.graph_read_stats()?;
    let blob = blob_accounting(store)?;
    stats["blob_accounting"] = blob.clone();
    let disk = disk_space(store.state_root());
    if let Some(disk) = disk {
        stats["disk_free_bytes"] = json!(disk.available_bytes);
        stats["disk_total_bytes"] = json!(disk.total_bytes);
        stats["disk_free_ratio"] = json!(if disk.total_bytes > 0 {
            disk.available_bytes as f64 / disk.total_bytes as f64
        } else {
            0.0
        });
    }
    let warnings = storage_warnings(&stats, &blob, disk);
    let status = if warnings
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["severity"] == "critical"))
    {
        "critical"
    } else if warnings.as_array().is_some_and(|items| !items.is_empty()) {
        "warning"
    } else {
        "ok"
    };
    stats["status"] = json!(status);
    stats["warnings"] = warnings;
    Ok(stats)
}

#[derive(Clone, Copy)]
struct DiskSpace { available_bytes: u64, total_bytes: u64 }

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    while !current.exists() {
        match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => current = parent.to_path_buf(),
            _ => return PathBuf::from("."),
        }
    }
    current
}

#[cfg(windows)]
fn disk_space(path: &Path) -> Option<DiskSpace> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let ancestor = existing_ancestor(path);
    let wide: Vec<u16> = ancestor
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
    if ok == 0 { None } else { Some(DiskSpace { available_bytes: available, total_bytes: total }) }
}

#[cfg(unix)]
fn disk_space(path: &Path) -> Option<DiskSpace> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let ancestor = existing_ancestor(path);
    let c_path = CString::new(ancestor.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block_size = stat.f_frsize as u64;
    Some(DiskSpace {
        available_bytes: (stat.f_bavail as u64).saturating_mul(block_size),
        total_bytes: (stat.f_blocks as u64).saturating_mul(block_size),
    })
}

#[cfg(not(any(windows, unix)))]
fn disk_space(_path: &Path) -> Option<DiskSpace> {
    None
}

/// Blob accounting separate from raw directory bytes.
fn blob_accounting(store: &Store) -> Result<Value> {
    let sizes = store.artifact_sizes()?;
    let mut protected: BTreeSet<String> = crate::drift::referenced_digests(store)?;
    protected.extend(store.object_pins()?);
    let objects = store.state_root().join("objects").join("sha256");
    let mut disk: BTreeMap<String, u64> = BTreeMap::new();
    if let Ok(prefixes) = fs::read_dir(&objects) {
        for prefix in prefixes.flatten() {
            let prefix_path = prefix.path();
            if !prefix_path.is_dir() {
                continue;
            }
            let prefix_name = prefix.file_name().to_string_lossy().to_string();
            let Ok(entries) = fs::read_dir(&prefix_path) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let digest = format!(
                    "sha256:{}{}",
                    prefix_name,
                    entry.file_name().to_string_lossy()
                );
                disk.insert(digest, metadata.len());
            }
        }
    }
    let disk_bytes: u64 = disk.values().sum();
    let artifact_bytes: u64 = sizes.values().sum();
    let unreferenced: Vec<(&String, &u64)> = disk
        .iter()
        .filter(|(digest, _)| !protected.contains(*digest))
        .collect();
    let unreferenced_bytes: u64 = unreferenced.iter().map(|(_, size)| **size).sum();
    let orphan: Vec<(&String, &u64)> = disk
        .iter()
        .filter(|(digest, _)| !sizes.contains_key(*digest))
        .collect();
    let orphan_bytes: u64 = orphan.iter().map(|(_, size)| **size).sum();
    let missing: Vec<&String> = protected
        .iter()
        .filter(|digest| !disk.contains_key(*digest))
        .collect();
    let missing_bytes: u64 = missing
        .iter()
        .map(|digest| sizes.get(*digest).copied().unwrap_or(0))
        .sum();
    let referenced_bytes: u64 = protected
        .iter()
        .map(|digest| {
            disk.get(digest)
                .copied()
                .or_else(|| sizes.get(digest).copied())
                .unwrap_or(0)
        })
        .sum();
    Ok(json!({
        "artifact_rows": sizes.len(),
        "artifact_bytes": artifact_bytes,
        "cas_files": disk.len(),
        "cas_bytes": disk_bytes,
        "referenced_objects": protected.len(),
        "referenced_bytes": referenced_bytes,
        "unreferenced_objects": unreferenced.len(),
        "unreferenced_bytes": unreferenced_bytes,
        "orphan_files": orphan.len(),
        "orphan_bytes": orphan_bytes,
        "missing_referenced_objects": missing.len(),
        "missing_referenced_bytes": missing_bytes,
        "shared_references": store.shared_blob_references()?,
    }))
}

fn storage_warnings(stats: &Value, blob: &Value, disk: Option<DiskSpace>) -> Value {
    let mut warnings = Vec::new();
    let ratio = stats["freelist_ratio"].as_f64().unwrap_or(0.0);
    if ratio > FREELIST_THRESHOLD {
        warnings.push(json!({
            "code": "freelist_above_threshold",
            "severity": "warning",
            "message": format!(
                "SQLite freelist is {:.1}% of pages; run `archmeld storage compact --state <state> --apply`",
                ratio * 100.0
            ),
            "value": ratio,
            "threshold": FREELIST_THRESHOLD,
        }));
    }
    let wal_bytes = stats["wal_bytes"].as_u64().unwrap_or(0);
    if wal_bytes > WARN_WAL_BYTES {
        warnings.push(json!({
            "code": "wal_large",
            "severity": "warning",
            "message": "SQLite WAL is larger than 256 MiB; checkpoint or run storage compact",
            "value": wal_bytes,
            "threshold": WARN_WAL_BYTES,
        }));
    }
    let state_bytes: u64 = stats["component_bytes"]
        .as_object()
        .map(|components| components.values().filter_map(Value::as_u64).sum())
        .unwrap_or(0);
    if state_bytes > WARN_STATE_BYTES {
        warnings.push(json!({
            "code": "state_large",
            "severity": "warning",
            "message": "State root is larger than 2 GiB; review retention and run storage gc",
            "value": state_bytes,
            "threshold": WARN_STATE_BYTES,
        }));
    }
    let unreferenced_bytes = blob["unreferenced_bytes"].as_u64().unwrap_or(0);
    if unreferenced_bytes >= WARN_UNREFERENCED_BYTES {
        warnings.push(json!({
            "code": "unreferenced_blobs",
            "severity": "warning",
            "message": "Unreferenced CAS objects exceed 64 MiB; run `archmeld storage gc --state <state> --apply`",
            "value": unreferenced_bytes,
            "threshold": WARN_UNREFERENCED_BYTES,
        }));
    }
    let unclassified_bytes = stats["unclassified_bytes"].as_u64().unwrap_or(0);
    if unclassified_bytes > 0 {
        warnings.push(json!({
            "code": "unclassified_state_entries",
            "severity": "warning",
            "message": "State root contains paths not registered in the artifact registry; account or remove them",
            "value": unclassified_bytes,
            "threshold": 0,
        }));
    }
    if let Some(disk) = disk {
        if disk.available_bytes < CRITICAL_FREE_BYTES {
            warnings.push(json!({
                "code": "disk_space_critical",
                "severity": "critical",
                "message": "Free disk space on the state volume is below 128 MiB",
                "value": disk.available_bytes,
                "threshold": CRITICAL_FREE_BYTES,
            }));
        } else if disk.available_bytes < WARN_FREE_BYTES {
            warnings.push(json!({
                "code": "disk_space_low",
                "severity": "warning",
                "message": "Free disk space on the state volume is below 1 GiB",
                "value": disk.available_bytes,
                "threshold": WARN_FREE_BYTES,
            }));
        }
    }
    Value::Array(warnings)
}

pub fn compact_storage(store: &mut Store, dry_run: bool) -> Result<Value> {
    let before = storage_status(store)?;
    let pages = before["page_count"].as_i64().unwrap_or(0);
    let free = before["freelist_count"].as_i64().unwrap_or(0);
    let ratio = if pages > 0 {
        free as f64 / pages as f64
    } else {
        0.0
    };
    let auto_vacuum = before["auto_vacuum"].as_i64().unwrap_or(0);
    // Dry-run stays read-only; only --apply checkpoints or VACUUMs.
    let after_checkpoint = if dry_run {
        before.clone()
    } else {
        store.checkpoint(true)?;
        storage_status(store)?
    };
    // Legacy auto_vacuum=0 headers need one explicit VACUUM to rewrite.
    let legacy_auto_vacuum = auto_vacuum == 0;
    let should_vacuum = ratio > FREELIST_THRESHOLD || legacy_auto_vacuum;
    if dry_run || !should_vacuum {
        return Ok(json!({
            "dry_run": dry_run,
            "compacted": false,
            "freelist_ratio": ratio,
            "threshold": FREELIST_THRESHOLD,
            "auto_vacuum": auto_vacuum,
            "legacy_auto_vacuum": legacy_auto_vacuum,
            "before": before,
            "after_checkpoint": after_checkpoint,
            "note": if should_vacuum {
                "run with --apply to VACUUM (legacy auto_vacuum=0 and/or freelist above threshold)"
            } else {
                "freelist is below threshold and auto_vacuum is configured"
            },
        }));
    }
    let before_bytes = before["db_bytes"].as_i64().unwrap_or(0);
    store.vacuum()?;
    store.checkpoint(true)?;
    let after = storage_status(store)?;
    let freed_bytes = (before_bytes - after["db_bytes"].as_i64().unwrap_or(0)).max(0);
    let run_id = record_storage_run(
        store,
        "compact",
        None,
        false,
        0,
        freed_bytes,
        &json!({"freelist_ratio": ratio, "threshold": FREELIST_THRESHOLD}),
    )?;
    Ok(json!({
        "dry_run": false,
        "compacted": true,
        "freelist_ratio": ratio,
        "threshold": FREELIST_THRESHOLD,
        "auto_vacuum": auto_vacuum,
        "legacy_auto_vacuum": legacy_auto_vacuum,
        "before": before,
        "after": after,
        "freed_bytes": freed_bytes,
        "run_id": run_id,
    }))
}

pub fn gc_storage(store: &mut Store, dry_run: bool, grace_seconds: i64) -> Result<Value> {
    crate::drift::gc_with_options(
        store,
        crate::drift::GcOptions {
            dry_run,
            grace_seconds,
        },
    )
}

/// Aggregate retention entry point for `storage prune`.
///
/// The request is a JSON object with `project_id` and one or more of
/// `runtime_days`, `index_runs_days`, `audit_days`, `jobs_days`,
/// `idempotency_days`, `events_before_sequence`.
pub fn prune_storage(store: &mut Store, request: &Value, dry_run: bool) -> Result<Value> {
    let project_id = request
        .get("project_id")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::invalid("project_id is required"))?
        .to_string();
    let snapshots_keep = request
        .get("snapshots_keep")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_i64()
                .filter(|keep| (1..=100_000).contains(keep))
                .ok_or_else(|| {
                    CoreError::invalid("snapshots_keep must be an integer in 1..=100000")
                })
        })
        .transpose()?;
    let clear_index_cache = request
        .get("clear_index_cache")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let runtime_days = optional_days(request, "runtime_days")?;
    let index_runs_days = optional_days(request, "index_runs_days")?;
    let audit_days = optional_days(request, "audit_days")?;
    let jobs_days = optional_days(request, "jobs_days")?;
    let idempotency_days = optional_days(request, "idempotency_days")?;
    let events_before_sequence = request
        .get("events_before_sequence")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_i64()
                .filter(|sequence| *sequence >= 0)
                .ok_or_else(|| {
                    CoreError::invalid("events_before_sequence must be a non-negative integer")
                })
        })
        .transpose()?;
    if snapshots_keep.is_none()
        && !clear_index_cache
        && runtime_days.is_none()
        && index_runs_days.is_none()
        && audit_days.is_none()
        && jobs_days.is_none()
        && idempotency_days.is_none()
        && events_before_sequence.is_none()
    {
        return Err(CoreError::invalid(
            "storage prune requires at least one retention policy",
        ));
    }
    let now = now_unix();
    let mut categories = serde_json::Map::new();
    let mut deleted_total = 0i64;
    if let Some(keep) = snapshots_keep {
        let result = crate::retention::prune_snapshots(
            store,
            &json!({
                "project_id": project_id.clone(),
                "keep_snapshots": keep,
                "dry_run": dry_run,
            }),
        )?;
        deleted_total += result["deleted_count"].as_i64().unwrap_or(0);
        categories.insert("snapshots".to_string(), result);
    }
    if let Some(days) = runtime_days {
        let result = prune_runtime_runs(store, &project_id, now - days * 86_400, dry_run)?;
        deleted_total += result["deleted_count"].as_i64().unwrap_or(0);
        categories.insert("runtime".to_string(), result);
    }
    if let Some(days) = index_runs_days {
        let (candidate_count, deleted_count) =
            store.prune_index_runs_before(&project_id, now - days * 86_400, dry_run)?;
        deleted_total += deleted_count;
        categories.insert(
            "index_runs".to_string(),
            json!({
                "candidate_count": candidate_count,
                "deleted_count": deleted_count,
            }),
        );
    }
    if let Some(days) = audit_days {
        let export_dir = store.state_root().join("exports").join("audit");
        let result =
            store.prune_access_before(now - days * 86_400, Some(&export_dir), dry_run)?;
        deleted_total += result["deleted_count"].as_i64().unwrap_or(0);
        categories.insert("access_audit".to_string(), result);
    }
    if let Some(days) = jobs_days {
        let (candidate_count, deleted_count) =
            store.prune_terminal_jobs_before(&project_id, now - days * 86_400, dry_run)?;
        deleted_total += deleted_count;
        categories.insert(
            "jobs".to_string(),
            json!({
                "candidate_count": candidate_count,
                "deleted_count": deleted_count,
                "terminal_only": true,
            }),
        );
    }
    if let Some(days) = idempotency_days {
        let (candidate_count, deleted_count) =
            store.prune_idempotency_before(&project_id, now - days * 86_400, dry_run)?;
        deleted_total += deleted_count;
        categories.insert(
            "idempotency".to_string(),
            json!({
                "candidate_count": candidate_count,
                "deleted_count": deleted_count,
            }),
        );
    }
    if let Some(sequence) = events_before_sequence {
        let result = prune_events(store, &project_id, sequence, dry_run)?;
        deleted_total += result["deleted_count"].as_i64().unwrap_or(0);
        categories.insert("events".to_string(), result);
    }
    if clear_index_cache {
        let result = clear_index_caches(store, dry_run)?;
        deleted_total += result["deleted_count"].as_i64().unwrap_or(0);
        categories.insert("index_cache".to_string(), result);
    }
    if !dry_run {
        let _ = store.checkpoint(true);
        let _ = store.reclaim_free_pages();
    }
    // Audit summary keeps candidate lists out of storage_runs.
    let mut summary = serde_json::Map::new();
    for (name, value) in &categories {
        summary.insert(
            name.clone(),
            json!({
                "candidate_count": value["candidate_count"],
                "deleted_count": value["deleted_count"],
            }),
        );
    }
    let run_id = if dry_run {
        Value::Null
    } else {
        json!(record_storage_run(
            store,
            "prune",
            Some(&project_id),
            false,
            deleted_total,
            0,
            &json!({"project_id": project_id.clone(), "categories": summary}),
        )?)
    };
    Ok(json!({
        "dry_run": dry_run,
        "project_id": project_id,
        "deleted_count": deleted_total,
        "categories": categories,
        "storage_run_id": run_id,
    }))
}

fn optional_days(request: &Value, key: &str) -> Result<Option<i64>> {
    request
        .get(key)
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_i64()
                .filter(|days| *days >= 0)
                .ok_or_else(|| CoreError::invalid(format!("{key} must be a non-negative integer")))
        })
        .transpose()
}

fn prune_runtime_runs(
    store: &mut Store,
    project_id: &str,
    cutoff: i64,
    dry_run: bool,
) -> Result<Value> {
    let candidates = store.runtime_run_candidates(project_id, cutoff)?;
    let mut eligible = Vec::new();
    let mut retained = Vec::new();
    for candidate in candidates {
        let run_id = candidate["run_id"].as_str().unwrap_or("").to_string();
        let evidence_id = format!("evidence.runtime.{run_id}");
        let reasons = store.runtime_run_reference_reasons(
            project_id,
            &run_id,
            &evidence_id,
            candidate["artifact_digest"].as_str(),
        )?;
        if reasons.is_empty() {
            eligible.push((candidate, evidence_id));
        } else {
            retained.push(json!({
                "run_id": run_id,
                "snapshot_id": candidate["snapshot_id"],
                "reasons": reasons,
            }));
        }
    }
    let mut deleted_count = 0i64;
    let mut released = Vec::new();
    if !dry_run {
        for (candidate, evidence_id) in &eligible {
            let run_id = candidate["run_id"].as_str().unwrap_or("");
            let snapshot_id = candidate["snapshot_id"].as_str();
            released.extend(store.delete_runtime_run(
                project_id,
                run_id,
                snapshot_id,
                evidence_id,
            )?);
            deleted_count += 1;
        }
        released.sort();
        released.dedup();
        let _ = store.checkpoint(true);
    }
    Ok(json!({
        "cutoff_at": cutoff,
        "candidate_count": eligible.len(),
        "deleted_count": deleted_count,
        "candidates": eligible.iter().map(|(candidate, _)| candidate.clone()).collect::<Vec<_>>(),
        "retained": retained,
        "released_artifact_digests": if dry_run { Value::Null } else { json!(released) },
    }))
}

fn prune_events(
    store: &mut Store,
    project_id: &str,
    before_sequence: i64,
    dry_run: bool,
) -> Result<Value> {
    let candidate_count = store.count_events_before(project_id, before_sequence)?;
    let deleted = if dry_run {
        0
    } else {
        events::prune_events_before(store, project_id, before_sequence as u64)?
    };
    Ok(json!({
        "before_sequence": before_sequence,
        "candidate_count": candidate_count,
        "deleted_count": deleted,
        "oldest_sequence": store.event_watermark(project_id)?,
    }))
}

fn directory_bytes(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total += directory_bytes(&entry.path());
        } else if let Ok(metadata) = entry.metadata() {
            total += metadata.len();
        }
    }
    total
}

/// Delete rebuildable helper parse caches (`index-graph` RocksDB and
/// `codegraph` IndexState). The next index falls back to a full parse.
pub(crate) fn clear_index_caches(store: &Store, dry_run: bool) -> Result<Value> {
    let mut paths = Vec::new();
    let mut total_bytes = 0u64;
    for name in ["index-graph", "codegraph"] {
        let path = store.root().join(name);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let bytes = if metadata.is_dir() {
            directory_bytes(&path)
        } else {
            metadata.len()
        };
        paths.push(json!({
            "path": path.to_string_lossy(),
            "bytes": bytes,
        }));
        total_bytes += bytes;
        if dry_run {
            continue;
        }
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            #[cfg(windows)]
            {
                if fs::remove_dir(&path).is_err() {
                    fs::remove_file(&path)?;
                }
            }
            #[cfg(not(windows))]
            {
                fs::remove_file(&path)?;
            }
        } else if metadata.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(json!({
        "dry_run": dry_run,
        "cleared": !dry_run && !paths.is_empty(),
        "candidate_count": paths.len(),
        "deleted_count": if dry_run { 0 } else { paths.len() },
        "bytes_freed": if dry_run { 0 } else { total_bytes },
        "paths": paths,
    }))
}

pub(crate) fn record_storage_run(
    store: &mut Store,
    kind: &str,
    project_id: Option<&str>,
    dry_run: bool,
    deleted_count: i64,
    freed_bytes: i64,
    details: &Value,
) -> Result<String> {
    let now = now_unix();
    let sequence = STORAGE_RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let run_id = format!(
        "storage.{kind}.{}",
        hash::short_bytes(
            format!(
                "{kind}:{}:{now}:{}:{sequence}",
                project_id.unwrap_or("global"),
                std::process::id()
            )
            .as_bytes(),
            16
        )
    );
    store.insert_storage_run(
        &run_id,
        kind,
        project_id,
        dry_run,
        deleted_count,
        freed_bytes,
        &serde_json::to_string(details)
            .map_err(|error| CoreError::Storage(format!("storage run details: {error}")))?,
        now,
    )?;
    Ok(run_id)
}

/// Accepts either `--older-than-hours` or `--older-than-days` style integers.
pub fn duration_seconds(value: i64, unit_seconds: i64) -> Result<i64> {
    if value < 0 {
        return Err(CoreError::invalid("retention duration must be non-negative"));
    }
    Ok(value.saturating_mul(unit_seconds))
}

/// The maintenance lock path is exposed for tests and operator diagnostics.
pub fn maintenance_lock_path(state_root: &Path) -> PathBuf {
    state_root.join(".maintenance.lock")
}
