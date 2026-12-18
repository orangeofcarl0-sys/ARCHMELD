// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Registry-backed lifecycle for filesystem working trees and retained sandboxes.
//!
//! A producer registers a state-root path with its owner and expiry. Normal
//! completion releases (removes) it; debug retention marks it `retained` with
//! a bounded TTL. Maintenance sweeps expired active/retained rows under the
//! maintenance lock and only removes paths proven to be inside this state root.

use super::{now_unix, Store};
use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path};

pub(crate) const DEFAULT_RETAINED_TTL_SECONDS: i64 = 7 * 86_400;

pub fn default_retained_expiry(now: i64) -> i64 {
    now.saturating_add(DEFAULT_RETAINED_TTL_SECONDS)
}

pub struct WorkingCopySpec<'a> {
    pub kind: &'a str,
    pub project_id: Option<&'a str>,
    pub owner_type: &'a str,
    pub owner_id: &'a str,
    pub path: &'a Path,
    pub expires_at: Option<i64>,
    pub reason: Option<&'a str>,
}

pub(crate) fn working_copy_id(kind: &str, path: &Path) -> String {
    format!(
        "wc.{}",
        hash::short_bytes(
            format!("{kind}:{}", path.to_string_lossy()).as_bytes(),
            32
        )
    )
}

fn path_bytes(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.file_type().is_symlink() {
        return metadata.len();
    }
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

fn safe_registered_path(store: &Store, path: &Path) -> Result<bool> {
    if path.as_os_str().is_empty() {
        return Ok(false);
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Ok(false);
    }
    let root = fs::canonicalize(store.root()).map_err(CoreError::from)?;
    let candidate = if path.exists() {
        let metadata = fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() {
            // Never follow a link when removing; only check its lexical parent.
            path.parent()
                .and_then(|parent| fs::canonicalize(parent).ok())
                .map(|parent| parent.join(path.file_name().unwrap_or_default()))
                .unwrap_or_else(|| path.to_path_buf())
        } else {
            fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
    } else {
        let mut current = path.to_path_buf();
        while !current.exists() {
            match current.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => current = parent.to_path_buf(),
                _ => return Ok(false),
            }
        }
        let parent = fs::canonicalize(&current).map_err(CoreError::from)?;
        let relative = path
            .strip_prefix(&current)
            .map_err(|_| CoreError::Storage("working copy path escapes state root".into()))?;
        parent.join(relative)
    };
    if candidate == root {
        return Ok(false);
    }
    Ok(candidate.starts_with(&root))
}

fn remove_registered_path(store: &Store, path: &Path) -> Result<(bool, u64)> {
    if !safe_registered_path(store, path)? {
        return Err(CoreError::Storage(format!(
            "refusing to remove working copy outside state root: {}",
            path.display()
        )));
    }
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return Ok((false, 0));
    };
    let bytes = path_bytes(path);
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        #[cfg(windows)]
        {
            if fs::remove_dir(path).is_err() {
                fs::remove_file(path)?;
            }
        }
        #[cfg(not(windows))]
        {
            fs::remove_file(path)?;
        }
    } else if metadata.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok((true, bytes))
}

impl Store {
    /// Register or refresh a working tree owned by an operation.
    pub fn register_working_copy(&mut self, spec: &WorkingCopySpec<'_>) -> Result<String> {
        let id = working_copy_id(spec.kind, spec.path);
        let bytes = path_bytes(spec.path) as i64;
        let now = now_unix();
        self.conn.execute(
            "INSERT INTO working_copies
             (working_id, kind, project_id, owner_type, owner_id, path, state, bytes,
              created_at, updated_at, expires_at, reason)
             VALUES (?1,?2,?3,?4,?5,?6,'active',?7,?8,?8,?9,?10)
             ON CONFLICT(working_id) DO UPDATE SET
               project_id=excluded.project_id,
               owner_type=excluded.owner_type,
               owner_id=excluded.owner_id,
               path=excluded.path,
               state='active',
               bytes=excluded.bytes,
               updated_at=excluded.updated_at,
               expires_at=excluded.expires_at,
               reason=excluded.reason",
            (
                &id,
                spec.kind,
                spec.project_id,
                spec.owner_type,
                spec.owner_id,
                spec.path.to_string_lossy().to_string(),
                bytes,
                now,
                spec.expires_at,
                spec.reason,
            ),
        )?;
        Ok(id)
    }

    pub fn retain_working_copy(
        &mut self,
        working_id: &str,
        reason: &str,
        expires_at: Option<i64>,
    ) -> Result<()> {
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM working_copies WHERE working_id=?1",
            (working_id,),
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Ok(());
        }
        let bytes: i64 = self.conn.query_row(
            "SELECT path FROM working_copies WHERE working_id=?1",
            (working_id,),
            |row| row.get::<_, String>(0),
        ).map(|path| path_bytes(Path::new(&path)) as i64).unwrap_or(0);
        self.conn.execute(
            "UPDATE working_copies
             SET state='retained', bytes=?2, updated_at=?3, expires_at=?4, reason=?5
             WHERE working_id=?1",
            (working_id, bytes, now_unix(), expires_at, reason),
        )?;
        Ok(())
    }

    /// Remove the registered working tree and release its metadata row.
    pub fn release_working_copy(&mut self, working_id: &str) -> Result<(bool, u64)> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM working_copies WHERE working_id=?1",
                (working_id,),
                |row| row.get(0),
            )
            .ok();
        let Some(path) = row else {
            return Ok((false, 0));
        };
        let result = remove_registered_path(self, Path::new(&path));
        match result {
            Ok(removed) => {
                self.conn
                    .execute("DELETE FROM working_copies WHERE working_id=?1", (working_id,))?;
                Ok(removed)
            }
            Err(error) => Err(error),
        }
    }

    /// Update a working copy's state from whether its path still exists. If the
    /// path was already removed by the producer, release its row; otherwise
    /// keep it retained with the supplied TTL (or release when not retained).
    pub fn settle_working_copy(
        &mut self,
        kind: &str,
        path: &Path,
        retain: bool,
        reason: Option<&str>,
        expires_at: Option<i64>,
    ) -> Result<()> {
        let id = working_copy_id(kind, path);
        let exists = fs::symlink_metadata(path).is_ok();
        if !exists {
            self.conn
                .execute("DELETE FROM working_copies WHERE working_id=?1", (&id,))?;
            return Ok(());
        }
        if retain {
            let bytes = path_bytes(path) as i64;
            self.conn.execute(
                "INSERT INTO working_copies
                 (working_id, kind, project_id, owner_type, owner_id, path, state, bytes,
                  created_at, updated_at, expires_at, reason)
                 VALUES (?1,?2,NULL,'working_copy',?3,?4,'retained',?5,?6,?6,?7,?8)
                 ON CONFLICT(working_id) DO UPDATE SET
                   state='retained', bytes=excluded.bytes, updated_at=excluded.updated_at,
                   expires_at=excluded.expires_at, reason=excluded.reason",
                (
                    &id,
                    kind,
                    path.file_name().and_then(|name| name.to_str()).unwrap_or(kind),
                    path.to_string_lossy().to_string(),
                    bytes,
                    now_unix(),
                    expires_at,
                    reason,
                ),
            )?;
        } else {
            self.release_working_copy(&id)?;
        }
        Ok(())
    }

    pub fn list_working_copies(&self) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(
            "SELECT working_id,kind,project_id,owner_type,owner_id,path,state,bytes,
                    created_at,updated_at,expires_at,reason
             FROM working_copies ORDER BY updated_at DESC, working_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(json!({
                "working_id": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "project_id": row.get::<_, Option<String>>(2)?,
                "owner_type": row.get::<_, String>(3)?,
                "owner_id": row.get::<_, String>(4)?,
                "path": row.get::<_, String>(5)?,
                "state": row.get::<_, String>(6)?,
                "bytes": row.get::<_, i64>(7)?,
                "created_at": row.get::<_, i64>(8)?,
                "updated_at": row.get::<_, i64>(9)?,
                "expires_at": row.get::<_, Option<i64>>(10)?,
                "reason": row.get::<_, Option<String>>(11)?,
            }))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn working_copy_summary(&self) -> Result<Value> {
        let mut by_kind = serde_json::Map::new();
        let mut by_state = serde_json::Map::new();
        let mut total_bytes = 0i64;
        let copies = self.list_working_copies()?;
        for copy in &copies {
            let kind = copy["kind"].as_str().unwrap_or("unknown");
            let state = copy["state"].as_str().unwrap_or("unknown");
            let bytes = copy["bytes"].as_i64().unwrap_or(0);
            total_bytes += bytes;
            let kind_entry = by_kind
                .entry(kind.to_string())
                .or_insert_with(|| json!({"count": 0, "bytes": 0}));
            kind_entry["count"] = json!(kind_entry["count"].as_i64().unwrap_or(0) + 1);
            kind_entry["bytes"] = json!(kind_entry["bytes"].as_i64().unwrap_or(0) + bytes);
            let state_entry = by_state
                .entry(state.to_string())
                .or_insert_with(|| json!({"count": 0, "bytes": 0}));
            state_entry["count"] = json!(state_entry["count"].as_i64().unwrap_or(0) + 1);
            state_entry["bytes"] = json!(state_entry["bytes"].as_i64().unwrap_or(0) + bytes);
        }
        Ok(json!({
            "count": copies.len(),
            "bytes": total_bytes,
            "by_kind": by_kind,
            "by_state": by_state,
            "entries": copies,
        }))
    }

    /// Sweep expired active/retained working copies. Caller holds the
    /// maintenance lock for `?apply`, or passes `dry_run=true`.
    pub fn cleanup_working_copies(&mut self, now: i64, dry_run: bool) -> Result<Value> {
        let rows: Vec<(String, String, String, i64, Option<i64>)> = {
            let mut statement = self.conn.prepare(
                "SELECT working_id,path,state,bytes,expires_at FROM working_copies
                 WHERE state IN ('active','retained','orphaned')
                   AND expires_at IS NOT NULL AND expires_at <= ?1
                 ORDER BY working_id",
            )?;
            let rows = statement.query_map((now,), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut candidates = Vec::new();
        let mut deleted = 0usize;
        let mut freed = 0u64;
        let mut skipped = Vec::new();
        for (working_id, path, state, bytes, expires_at) in rows {
            candidates.push(json!({
                "working_id": working_id,
                "path": path,
                "kind_state": state,
                "bytes": bytes,
                "expires_at": expires_at,
            }));
            if dry_run {
                continue;
            }
            match remove_registered_path(self, Path::new(&path)) {
                Ok((removed, removed_bytes)) => {
                    self.conn
                        .execute("DELETE FROM working_copies WHERE working_id=?1", (&working_id,))?;
                    if removed {
                        deleted += 1;
                        freed += removed_bytes.max(bytes.max(0) as u64);
                    }
                }
                Err(error) => skipped.push(json!({
                    "working_id": working_id,
                    "path": path,
                    "reason": error.to_string(),
                })),
            }
        }
        if !dry_run {
            // Released rows are not roots; prune stale bookkeeping rows.
            self.conn.execute(
                "DELETE FROM working_copies WHERE state='released'",
                [],
            )?;
        }
        Ok(json!({
            "dry_run": dry_run,
            "candidate_count": candidates.len(),
            "deleted_count": deleted,
            "freed_bytes": freed,
            "candidates": candidates,
            "skipped": skipped,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn registered_working_copy_release_removes_only_state_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("state")).unwrap();
        let path = store.root().join("staging").join("p").join("c");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("a.txt"), b"hello").unwrap();
        let id = store
            .register_working_copy(&WorkingCopySpec {
                kind: "changeset_staging",
                project_id: Some("p"),
                owner_type: "changeset",
                owner_id: "c",
                path: &path,
                expires_at: None,
                reason: None,
            })
            .unwrap();
        assert_eq!(store.working_copy_summary().unwrap()["count"], 1);
        let (removed, bytes) = store.release_working_copy(&id).unwrap();
        assert!(removed);
        assert!(bytes >= 5);
        assert!(!path.exists());
        assert_eq!(store.working_copy_summary().unwrap()["count"], 0);
    }

    #[test]
    fn cleanup_respects_expiry_and_never_removes_outside_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("state")).unwrap();
        let path = store.root().join("scenario-sandboxes").join("x");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("a.txt"), b"world").unwrap();
        store
            .register_working_copy(&WorkingCopySpec {
                kind: "scenario_sandbox",
                project_id: None,
                owner_type: "working_copy",
                owner_id: "x",
                path: &path,
                expires_at: Some(now_unix() - 10),
                reason: Some("failed"),
            })
            .unwrap();
        let dry = store.cleanup_working_copies(now_unix(), true).unwrap();
        assert_eq!(dry["candidate_count"], 1);
        assert!(path.exists());
        let applied = store.cleanup_working_copies(now_unix(), false).unwrap();
        assert_eq!(applied["deleted_count"], 1);
        assert!(!path.exists());
        assert_eq!(store.working_copy_summary().unwrap()["count"], 0);
    }
}
