// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Shared CAS write/read helpers and content-defined export proof storage.

use super::{now_unix, Store};
use crate::artifact::{self, ArtifactManifest, ChunkRef};
use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

/// Store bytes and insert the artifact metadata row inside the caller's
/// transaction. The object file is fsynced before the row becomes visible.
pub(crate) fn put_blob_in_tx(
    tx: &rusqlite::Transaction<'_>,
    objects: &Path,
    bytes: &[u8],
    media_type: &str,
    artifact_kind: Option<&str>,
) -> Result<String> {
    let digest = hash::digest_bytes(bytes);
    let size = bytes.len() as u64;
    let existing: Option<i64> = tx
        .query_row(
            "SELECT size_bytes FROM artifacts WHERE digest=?1",
            (&digest,),
            |row| row.get(0),
        )
        .ok();
    if let Some(existing) = existing {
        if existing.max(0) as u64 != size {
            return Err(CoreError::Storage(format!(
                "artifact {digest} is indexed with size {existing} but new bytes have size {size}"
            )));
        }
        if let Some(kind) = artifact_kind {
            tx.execute(
                "UPDATE artifacts SET artifact_kind=COALESCE(artifact_kind, ?2) WHERE digest=?1",
                (&digest, kind),
            )?;
        }
        return Ok(digest);
    }
    let hex = digest.strip_prefix("sha256:").unwrap_or(&digest);
    let (prefix, rest) = hex.split_at(2.min(hex.len()));
    let path = objects.join("sha256").join(prefix).join(rest);
    if !path.exists() {
        let tmp_dir = objects.join("tmp");
        fs::create_dir_all(&tmp_dir)?;
        let temp = tmp_dir.join(format!(
            "{}.{}.{}.tmp",
            digest.replace(':', "-"),
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        if path.exists() {
            fs::remove_file(&temp)?;
        } else {
            fs::rename(&temp, &path)?;
        }
    }
    let is_utf8 = std::str::from_utf8(bytes).is_ok();
    tx.execute(
        "INSERT INTO artifacts (digest, size_bytes, media_type, encoding, created_at, artifact_kind)
         VALUES (?1,?2,?3,?4,?5,?6)",
        (
            &digest,
            size as i64,
            media_type,
            if is_utf8 { "utf-8" } else { "binary" },
            now_unix(),
            artifact_kind,
        ),
    )?;
    Ok(digest)
}

impl Store {
    /// Read a JSON chunk through the shared digest-keyed bounded LRU cache.
    pub(crate) fn read_chunk_json_cached(&self, digest: &str, label: &str) -> Result<Arc<Value>> {
        {
            let mut cache = self
                .chunk_cache
                .lock()
                .map_err(|_| CoreError::Storage("chunk cache lock poisoned".into()))?;
            if let Some(hit) = cache.get(digest) {
                return Ok(hit);
            }
            cache.misses += 1;
        }
        let bytes = self.read_blob(digest)?.ok_or_else(|| {
            CoreError::Storage(format!("{label} {digest} is missing from the object store"))
        })?;
        let value: Value = if bytes.starts_with(&[0x1f, 0x8b]) {
            artifact::gunzip_value(&bytes, label)?
        } else {
            serde_json::from_slice(&bytes)
                .map_err(|error| CoreError::Storage(format!("parse {label}: {error}")))?
        };
        let size = serde_json::to_vec(&value)
            .map(|raw| raw.len())
            .unwrap_or(1);
        let value = Arc::new(value);
        if let Ok(mut cache) = self.chunk_cache.lock() {
            cache.insert(digest.to_string(), value.clone(), size);
        }
        Ok(value)
    }

    /// Parse a compressed version-2 artifact manifest from CAS.
    pub(crate) fn read_manifest_blob(&self, digest: &str) -> Result<Option<ArtifactManifest>> {
        let Some(bytes) = self.read_blob(digest)? else {
            return Ok(None);
        };
        let manifest = artifact::parse_manifest(&bytes, true)
            .or_else(|_| artifact::parse_manifest(&bytes, false))?;
        Ok(Some(manifest))
    }

    /// Store an export proof as content-defined line-boundary chunks plus a
    /// small manifest. Returns the manifest digest (the evidence artifact).
    pub fn put_export_proof(&mut self, raw: &[u8]) -> Result<String> {
        let ranges = artifact::chunking::ndjson_chunk_ranges(raw);
        let mut manifest = ArtifactManifest::new("export_proof", raw.len() as u64);
        manifest.content_digest = Some(hash::digest_bytes(raw));
        let objects = self.objects.clone();
        let tx = self.conn.transaction()?;
        let mut offset = 0u64;
        for (index, (start, end)) in ranges.iter().enumerate() {
            let slice = &raw[*start..*end];
            let compressed = artifact::gzip_deterministic(slice)?;
            let digest = put_blob_in_tx(
                &tx,
                &objects,
                &compressed,
                "application/gzip",
                Some("export_chunk"),
            )?;
            let line_count = slice.iter().filter(|byte| **byte == b'\n').count() as u64
                + u64::from(!slice.is_empty() && !slice.ends_with(b"\n"));
            manifest.chunks.push(ChunkRef {
                index: index as u64,
                digest,
                size: slice.len() as u64,
                count: Some(line_count),
                offset: Some(offset),
            });
            offset += slice.len() as u64;
        }
        let manifest_bytes = artifact::manifest_bytes(&manifest)?;
        let digest = put_blob_in_tx(
            &tx,
            &objects,
            &manifest_bytes,
            "application/gzip",
            Some("export_proof"),
        )?;
        tx.commit()?;
        Ok(digest)
    }

    /// Resolve an export proof (new chunked manifest or legacy compressed
    /// blob) back to the exact original NDJSON bytes.
    pub fn resolve_export_proof(&self, digest: &str) -> Result<Vec<u8>> {
        let bytes = self.read_blob(digest)?.ok_or_else(|| {
            CoreError::not_found(format!("export proof {digest} is not in the object store"))
        })?;
        let kind: Option<String> = self
            .conn
            .query_row(
                "SELECT artifact_kind FROM artifacts WHERE digest=?1",
                (digest,),
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten();
        if kind.as_deref() == Some("export_proof") {
            let manifest = artifact::parse_manifest(&bytes, true)?;
            if manifest.kind != "export_proof" {
                return Err(CoreError::Storage(format!(
                    "artifact {digest} is tagged export_proof but its manifest kind is {}",
                    manifest.kind
                )));
            }
            let mut output = Vec::with_capacity(manifest.total_bytes.min(usize::MAX as u64) as usize);
            let mut expected_offset = 0u64;
            for (position, chunk) in manifest.chunks.iter().enumerate() {
                if chunk.index != position as u64 {
                    return Err(CoreError::Storage(format!(
                        "export proof {digest} chunk index {} is not sequential",
                        chunk.index
                    )));
                }
                if let Some(offset) = chunk.offset {
                    if offset != expected_offset {
                        return Err(CoreError::Storage(format!(
                            "export proof {digest} chunk {} offset {offset} does not match {expected_offset}",
                            chunk.index
                        )));
                    }
                }
                let chunk_bytes = self.read_blob(&chunk.digest)?.ok_or_else(|| {
                    CoreError::Storage(format!(
                        "export proof {digest} chunk {} ({}) is missing",
                        chunk.index, chunk.digest
                    ))
                })?;
                let raw = if chunk_bytes.starts_with(&[0x1f, 0x8b]) {
                    artifact::gunzip_bytes(&chunk_bytes, "export chunk")?
                } else {
                    chunk_bytes
                };
                if raw.len() as u64 != chunk.size {
                    return Err(CoreError::Storage(format!(
                        "export proof {digest} chunk {} has {} bytes, manifest says {}",
                        chunk.index,
                        raw.len(),
                        chunk.size
                    )));
                }
                output.extend_from_slice(&raw);
                expected_offset += raw.len() as u64;
            }
            if output.len() as u64 != manifest.total_bytes {
                return Err(CoreError::Storage(format!(
                    "export proof {digest} reconstructed {} bytes, manifest says {}",
                    output.len(),
                    manifest.total_bytes
                )));
            }
            if let Some(expected) = &manifest.content_digest {
                let actual = hash::digest_bytes(&output);
                if &actual != expected {
                    return Err(CoreError::Storage(format!(
                        "export proof {digest} content digest mismatch: {actual} != {expected}"
                    )));
                }
            }
            return Ok(output);
        }
        if bytes.starts_with(&[0x1f, 0x8b]) {
            artifact::gunzip_bytes(&bytes, "export proof")
        } else {
            Ok(bytes)
        }
    }
}
