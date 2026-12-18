// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Single-authority snapshot manifest helpers.
//!
//! New snapshots keep only the small header fields in `snapshots.payload_json`
//! and store the canonical file list in the compressed CAS manifest; the
//! `files` table remains a rebuildable SQL projection for bounded queries.

use super::{now_unix, SnapshotInsert, Store};
use crate::artifact;
use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::{json, Value};

pub(crate) fn snapshot_identity(value: &Value) -> Result<String> {
    let mut identity = value.clone();
    if let Some(object) = identity.as_object_mut() {
        object.remove("created_at");
        object.remove("id");
    }
    hash::digest_value(&identity)
        .map_err(|err| CoreError::invalid(format!("snapshot identity: {err}")))
}

fn file_value(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "path": row.get::<_, String>(0)?,
        "blob_digest": row.get::<_, String>(1)?,
        "size_bytes": row.get::<_, i64>(2)? as u64,
        "role": row.get::<_, String>(3)?,
        "origin": row.get::<_, String>(4)?,
        "executable": row.get::<_, i64>(5)? != 0,
        "git_blob": row.get::<_, Option<String>>(6)?,
    }))
}

impl Store {
    pub(crate) fn snapshot_file_entries(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(
            "SELECT path, blob_digest, size_bytes, role, origin, executable, git_blob
             FROM files WHERE project_id=?1 AND snapshot_id=?2 ORDER BY path",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), file_value)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// Read the full contract snapshot object for either legacy or header-v2
    /// rows. Header-v2 reconstructs `files` from its derived SQL projection so
    /// a missing CAS manifest cannot make stored metadata unreadable.
    pub(crate) fn snapshot_payload_from_row(
        &self,
        project_id: &str,
        snapshot_id: &str,
        payload_format: &str,
        payload_json: &str,
    ) -> Result<Value> {
        let mut payload: Value = serde_json::from_str(payload_json)
            .map_err(|err| CoreError::Storage(format!("snapshot payload corrupt: {err}")))?;
        if payload_format == "header-v2" {
            payload["files"] = Value::Array(self.snapshot_file_entries(project_id, snapshot_id)?);
        }
        Ok(payload)
    }

    pub(crate) fn insert_snapshot_manifest(&mut self, insert: SnapshotInsert) -> Result<()> {
        super::validate::require_digest("snapshot_id", &insert.snapshot_id)?;
        super::validate::require_digest("config_digest", &insert.config_digest)?;
        super::validate::require_digest("environment_digest", &insert.environment_digest)?;
        super::validate::require_digest("exclusions_digest", &insert.exclusions_digest)?;
        super::validate::require_digest("manifest_artifact", &insert.manifest_artifact)?;
        if self.blob_info(&insert.manifest_artifact)?.is_none() {
            return Err(CoreError::invalid(format!(
                "snapshot manifest {} is not in the object store",
                insert.manifest_artifact
            )));
        }
        self.ensure_project_exists(&insert.project_id)?;
        let existing: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT payload_format, payload_json FROM snapshots WHERE snapshot_id=?1",
                (&insert.snapshot_id,),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        if let Some((format, payload_json)) = existing {
            let existing_value = self.snapshot_payload_from_row(
                &insert.project_id,
                &insert.snapshot_id,
                &format,
                &payload_json,
            )?;
            if snapshot_identity(&existing_value)? == snapshot_identity(&insert.payload)? {
                return Ok(());
            }
            return Err(CoreError::conflict(format!(
                "snapshot {} already exists with a different content identity",
                insert.snapshot_id
            )));
        }
        let mut seen_paths = std::collections::HashSet::new();
        for file in &insert.files {
            super::validate::validate_path("snapshot.files[].path", &file.path)?;
            super::validate::require_digest("snapshot.files[].blob_digest", &file.blob_digest)?;
            if !seen_paths.insert(file.path.clone()) {
                return Err(CoreError::invalid(format!(
                    "snapshot manifest has a duplicate path: {}",
                    file.path
                )));
            }
            if self.blob_info(&file.blob_digest)?.is_none() {
                return Err(CoreError::invalid(format!(
                    "snapshot file {} references blob {} that is not in the object store",
                    file.path, file.blob_digest
                )));
            }
        }
        let mut header = insert.payload.clone();
        if let Some(object) = header.as_object_mut() {
            object.remove("files");
        }
        let payload_json = hash::canonical_json(&header)
            .map_err(|err| CoreError::invalid(format!("snapshot header: {err}")))?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO snapshots
             (snapshot_id, project_id, config_digest, environment_digest, exclusions_digest,
              manifest_artifact, stable, coverage_json, payload_json, created_at, payload_format)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'header-v2')",
            (
                &insert.snapshot_id,
                &insert.project_id,
                &insert.config_digest,
                &insert.environment_digest,
                &insert.exclusions_digest,
                &insert.manifest_artifact,
                if insert.stable { 1 } else { 0 },
                serde_json::to_string(&insert.coverage).expect("coverage serializes"),
                payload_json,
                now_unix(),
            ),
        )?;
        for file in &insert.files {
            tx.execute(
                "INSERT INTO files
                 (project_id, snapshot_id, path, blob_digest, size_bytes, role, origin, executable, git_blob)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                (
                    &insert.project_id,
                    &insert.snapshot_id,
                    &file.path,
                    &file.blob_digest,
                    file.size_bytes as i64,
                    file.role.as_str(),
                    file.origin.as_str(),
                    if file.executable { 1 } else { 0 },
                    file.git_blob.as_deref(),
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Rebuild the derived `files` SQL projection from the immutable CAS
    /// manifest. This is safe to call after manually clearing the index.
    pub fn rebuild_snapshot_file_index(
        &mut self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<usize> {
        let manifest_artifact = self
            .snapshot_manifest_digest(project_id, snapshot_id)?
            .ok_or_else(|| CoreError::not_found("snapshot is not registered"))?;
        let bytes = self.read_blob_bytes(&manifest_artifact)?.ok_or_else(|| {
            CoreError::Storage("snapshot manifest object is missing from the CAS".into())
        })?;
        let payload = artifact::parse_compressed_or_plain_json(&bytes, "snapshot manifest")?;
        let files = payload["files"]
            .as_array()
            .ok_or_else(|| CoreError::Storage("snapshot manifest has no files array".into()))?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM files WHERE project_id=?1 AND snapshot_id=?2",
            (project_id, snapshot_id),
        )?;
        for file in files {
            let path = file["path"]
                .as_str()
                .ok_or_else(|| CoreError::Storage("snapshot file has no path".into()))?;
            let blob = file["blob_digest"]
                .as_str()
                .ok_or_else(|| CoreError::Storage("snapshot file has no blob_digest".into()))?;
            tx.execute(
                "INSERT INTO files
                 (project_id, snapshot_id, path, blob_digest, size_bytes, role, origin, executable, git_blob)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                (
                    project_id,
                    snapshot_id,
                    path,
                    blob,
                    file["size_bytes"].as_u64().unwrap_or(0) as i64,
                    file["role"].as_str().unwrap_or("other"),
                    file["origin"].as_str().unwrap_or("tracked"),
                    if file["executable"].as_bool().unwrap_or(false) { 1 } else { 0 },
                    file["git_blob"].as_str(),
                ),
            )?;
        }
        tx.commit()?;
        Ok(files.len())
    }
}
