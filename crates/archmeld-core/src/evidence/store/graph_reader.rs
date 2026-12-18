// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Lazy, bounded reader for version-2 content-addressed graph manifests.
//!
//! A reader holds only the small manifest and per-bucket bloom/sidecar
//! metadata; entity/relation chunks are loaded on demand into a byte-bounded
//! LRU cache shared across snapshots by content digest.

use super::{now_unix, Store};
use crate::artifact;
use crate::error::{CoreError, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(crate) const GRAPH_MANIFEST_V2: &str = "2.0";
pub(crate) const DEFAULT_CHUNK_CACHE_BYTES: usize = 64 * 1024 * 1024;
const BLOOM_BYTES: usize = 64;

pub(crate) fn bloom_keys_entity(
    id: &str,
    qualified_name: &str,
    backend_refs: Option<&Value>,
) -> Vec<String> {
    let mut keys = vec![
        format!("id:{id}"),
        format!("qn:{qualified_name}"),
    ];
    if let Some(refs) = backend_refs.and_then(Value::as_array) {
        for item in refs {
            if let (Some(adapter), Some(run), Some(backend)) = (
                item["adapter_id"].as_str(),
                item["run_id"].as_str(),
                item["backend_id"].as_str(),
            ) {
                keys.push(format!("backend:{adapter}\u{1f}{run}\u{1f}{backend}"));
            }
        }
    }
    keys
}

pub(crate) fn bloom_keys_relation(
    id: &str,
    source: &str,
    target: &str,
) -> Vec<String> {
    vec![
        format!("id:{id}"),
        format!("src:{source}"),
        format!("tgt:{target}"),
    ]
}

fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub(crate) fn bloom_build(keys: &[String]) -> Vec<u8> {
    let mut bits = vec![0u8; BLOOM_BYTES];
    let bit_count = (BLOOM_BYTES * 8) as u64;
    for key in keys {
        let digest = hash_bytes(key.as_bytes());
        let h1 = u64::from_le_bytes(digest[0..8].try_into().unwrap());
        let h2 = u64::from_le_bytes(digest[8..16].try_into().unwrap()) | 1;
        for index in 0..3u64 {
            let bit = ((h1.wrapping_add(index.wrapping_mul(h2))) % bit_count) as usize;
            bits[bit / 8] |= 1 << (bit % 8);
        }
    }
    bits
}

pub(crate) fn bloom_contains(bits: &[u8], key: &str) -> bool {
    if bits.len() != BLOOM_BYTES {
        return true;
    }
    let digest = hash_bytes(key.as_bytes());
    let h1 = u64::from_le_bytes(digest[0..8].try_into().unwrap());
    let h2 = u64::from_le_bytes(digest[8..16].try_into().unwrap()) | 1;
    let bit_count = (BLOOM_BYTES * 8) as u64;
    for index in 0..3u64 {
        let bit = ((h1.wrapping_add(index.wrapping_mul(h2))) % bit_count) as usize;
        if bits[bit / 8] & (1 << (bit % 8)) == 0 {
            return false;
        }
    }
    true
}

pub(crate) fn bloom_to_hex(bits: &[u8]) -> String {
    let mut text = String::with_capacity(bits.len() * 2);
    for byte in bits {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

pub(crate) fn bloom_from_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() != BLOOM_BYTES * 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(BLOOM_BYTES);
    let raw = text.as_bytes();
    for index in 0..BLOOM_BYTES {
        let hi = (raw[index * 2] as char).to_digit(16)?;
        let lo = (raw[index * 2 + 1] as char).to_digit(16)?;
        bytes.push(((hi << 4) | lo) as u8);
    }
    Some(bytes)
}

struct CacheEntry {
    value: Arc<Value>,
    bytes: usize,
}

pub(crate) struct ChunkCache {
    entries: HashMap<String, CacheEntry>,
    order: VecDeque<String>,
    bytes: usize,
    max_bytes: usize,
    pub reads: u64,
    pub misses: u64,
}

impl ChunkCache {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            max_bytes: max_bytes.max(1024),
            reads: 0,
            misses: 0,
        }
    }

    pub(crate) fn get(&mut self, digest: &str) -> Option<Arc<Value>> {
        self.reads += 1;
        self.entries.get(digest).map(|entry| entry.value.clone())
    }

    pub(crate) fn insert(&mut self, digest: String, value: Arc<Value>, bytes: usize) {
        if self.entries.contains_key(&digest) {
            return;
        }
        self.entries.insert(
            digest.clone(),
            CacheEntry {
                value,
                bytes: bytes.max(1),
            },
        );
        self.order.push_back(digest);
        self.bytes += bytes.max(1);
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    pub(crate) fn set_limit(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes.max(1024);
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub(crate) fn stats(&self) -> Value {
        json!({
            "entries": self.entries.len(),
            "bytes": self.bytes,
            "max_bytes": self.max_bytes,
            "reads": self.reads,
            "misses": self.misses,
        })
    }
}

#[derive(Clone)]
pub(crate) struct BucketMeta {
    pub bucket: String,
    pub digest: String,
    pub sidecar: Option<String>,
    pub count: u64,
    pub bloom: Option<Vec<u8>>,
}

pub(crate) struct GraphReader {
    objects: PathBuf,
    cache: Arc<Mutex<ChunkCache>>,
    pub project_id: String,
    pub snapshot_id: String,
    pub config_digest: String,
    pub manifest_digest: String,
    pub entity_buckets: Vec<BucketMeta>,
    pub relation_buckets: Vec<BucketMeta>,
    pub overlay_digest: Option<String>,
    pub summaries: Value,
}

fn parse_buckets(manifest: &Value, key: &str) -> Vec<BucketMeta> {
    manifest[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(BucketMeta {
                bucket: entry["bucket"].as_str()?.to_string(),
                digest: entry["digest"].as_str()?.to_string(),
                sidecar: entry["sidecar"].as_str().map(str::to_string),
                count: entry["count"].as_u64().unwrap_or(0),
                bloom: entry["bloom"].as_str().and_then(bloom_from_hex),
            })
        })
        .collect()
}

fn cas_bytes(objects: &Path, digest: &str) -> Result<Vec<u8>> {
    let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
    if hex.len() < 3 {
        return Err(CoreError::Storage(format!("invalid CAS digest {digest}")));
    }
    let path = objects.join("sha256").join(&hex[..2]).join(&hex[2..]);
    fs::read(&path).map_err(|error| {
        CoreError::Storage(format!(
            "graph chunk {digest} is unreadable ({}): {error}",
            path.display()
        ))
    })
}

impl GraphReader {
    fn chunk(&self, digest: &str) -> Result<Arc<Value>> {
        {
            let mut cache = self
                .cache
                .lock()
                .map_err(|_| CoreError::Storage("chunk cache lock poisoned".into()))?;
            if let Some(hit) = cache.get(digest) {
                return Ok(hit);
            }
            cache.misses += 1;
        }
        let bytes = cas_bytes(&self.objects, digest)?;
        let value = if bytes.starts_with(&[0x1f, 0x8b]) {
            artifact::gunzip_value(&bytes, "graph chunk")?
        } else {
            serde_json::from_slice(&bytes)
                .map_err(|error| CoreError::Storage(format!("graph chunk parse: {error}")))?
        };
        let size = serde_json::to_vec(&value)
            .map(|raw| raw.len())
            .unwrap_or(1);
        let value = Arc::new(value);
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(digest.to_string(), value.clone(), size);
        }
        Ok(value)
    }

    fn overlay(&self) -> Result<Option<Arc<Value>>> {
        match &self.overlay_digest {
            Some(digest) => Ok(Some(self.chunk(digest)?)),
            None => Ok(None),
        }
    }

    fn entity_value(
        &self,
        def: &Value,
        sidecar: Option<&Value>,
        index: usize,
    ) -> Result<(String, Value)> {
        let mut object = def
            .as_object()
            .cloned()
            .ok_or_else(|| CoreError::Storage("graph entity definition is not an object".into()))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::Storage("graph entity definition has no id".into()))?
            .to_string();
        let backend_refs = sidecar
            .and_then(Value::as_array)
            .and_then(|items| items.get(index))
            .cloned()
            .unwrap_or_else(|| json!([]));
        object.insert("project_id".to_string(), json!(self.project_id));
        object.insert("snapshot_id".to_string(), json!(self.snapshot_id));
        object.insert("config_digest".to_string(), json!(self.config_digest));
        object.insert("backend_refs".to_string(), backend_refs);
        Ok((id, Value::Object(object)))
    }

    fn relation_value(
        &self,
        def: &Value,
        sidecar: Option<&Value>,
        index: usize,
    ) -> Result<(String, Value)> {
        let mut object = def
            .as_object()
            .cloned()
            .ok_or_else(|| CoreError::Storage("graph relation definition is not an object".into()))?;
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::Storage("graph relation definition has no id".into()))?
            .to_string();
        let evidence_ids = sidecar
            .and_then(Value::as_array)
            .and_then(|items| items.get(index))
            .cloned()
            .unwrap_or_else(|| json!([]));
        object.insert("project_id".to_string(), json!(self.project_id));
        object.insert("snapshot_id".to_string(), json!(self.snapshot_id));
        object.insert("config_digest".to_string(), json!(self.config_digest));
        object.insert("evidence_ids".to_string(), evidence_ids);
        Ok((id, Value::Object(object)))
    }

    fn bucket_sidecar(&self, bucket: &BucketMeta) -> Result<Option<Arc<Value>>> {
        match &bucket.sidecar {
            Some(digest) => Ok(Some(self.chunk(digest)?)),
            None => Ok(None),
        }
    }

    pub(crate) fn entity(&self, entity_id: &str) -> Result<Option<Value>> {
        let key = format!("id:{entity_id}");
        for bucket in &self.entity_buckets {
            if let Some(bloom) = &bucket.bloom {
                if !bloom_contains(bloom, &key) {
                    continue;
                }
            }
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                if def["id"].as_str() == Some(entity_id) {
                    let (_, value) = self.entity_value(def, sidecar.as_deref(), index)?;
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn contains_entity(&self, entity_id: &str) -> Result<bool> {
        Ok(self.entity(entity_id)?.is_some())
    }

    pub(crate) fn find_by_qualified_name(&self, qualified_name: &str) -> Result<Option<Value>> {
        let key = format!("qn:{qualified_name}");
        let mut best: Option<(String, Value)> = None;
        for bucket in &self.entity_buckets {
            if let Some(bloom) = &bucket.bloom {
                if !bloom_contains(bloom, &key) {
                    continue;
                }
            }
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                if def["qualified_name"].as_str() != Some(qualified_name) {
                    continue;
                }
                let (id, value) = self.entity_value(def, sidecar.as_deref(), index)?;
                if best.as_ref().map(|(current, _)| id < *current).unwrap_or(true) {
                    best = Some((id, value));
                }
            }
        }
        Ok(best.map(|(_, value)| value))
    }

    pub(crate) fn entities_with_qualified_name(
        &self,
        qualified_name: &str,
    ) -> Result<Vec<Value>> {
        let key = format!("qn:{qualified_name}");
        let mut values = Vec::new();
        for bucket in &self.entity_buckets {
            if let Some(bloom) = &bucket.bloom {
                if !bloom_contains(bloom, &key) {
                    continue;
                }
            }
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                if def["qualified_name"].as_str() == Some(qualified_name) {
                    let (_, value) = self.entity_value(def, sidecar.as_deref(), index)?;
                    values.push(value);
                }
            }
        }
        Ok(values)
    }

    pub(crate) fn backend_mapping(
        &self,
        adapter_id: &str,
        run_id: &str,
        backend_id: &str,
    ) -> Result<Option<String>> {
        let key = format!("backend:{adapter_id}\u{1f}{run_id}\u{1f}{backend_id}");
        for bucket in &self.entity_buckets {
            if let Some(bloom) = &bucket.bloom {
                if !bloom_contains(bloom, &key) {
                    continue;
                }
            }
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let Some(sidecar) = self.bucket_sidecar(bucket)? else {
                continue;
            };
            let Some(refs_by_entity) = sidecar.as_array() else {
                continue;
            };
            for (index, def) in items.iter().enumerate() {
                let Some(refs) = refs_by_entity.get(index).and_then(Value::as_array) else {
                    continue;
                };
                for item in refs {
                    if item["adapter_id"].as_str() == Some(adapter_id)
                        && item["run_id"].as_str() == Some(run_id)
                        && item["backend_id"].as_str() == Some(backend_id)
                    {
                        if let Some(id) = def["id"].as_str() {
                            return Ok(Some(id.to_string()));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn for_each_entity<F>(&self, mut visit: F) -> Result<()>
    where
        F: FnMut(&str, Value) -> Result<()>,
    {
        for bucket in &self.entity_buckets {
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                let (id, value) = self.entity_value(def, sidecar.as_deref(), index)?;
                visit(&id, value)?;
            }
        }
        Ok(())
    }

    pub(crate) fn entity_ids(&self) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for bucket in &self.entity_buckets {
            let defs = self.chunk(&bucket.digest)?;
            for def in defs.as_array().into_iter().flatten() {
                if let Some(id) = def["id"].as_str() {
                    ids.push(id.to_string());
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    pub(crate) fn relation(&self, relation_id: &str) -> Result<Option<Value>> {
        let key = format!("id:{relation_id}");
        for bucket in &self.relation_buckets {
            if let Some(bloom) = &bucket.bloom {
                if !bloom_contains(bloom, &key) {
                    continue;
                }
            }
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                if def["id"].as_str() == Some(relation_id) {
                    let (_, value) = self.relation_value(def, sidecar.as_deref(), index)?;
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn for_each_relation<F>(&self, mut visit: F) -> Result<()>
    where
        F: FnMut(&str, Value) -> Result<()>,
    {
        for bucket in &self.relation_buckets {
            let defs = self.chunk(&bucket.digest)?;
            let Some(items) = defs.as_array() else {
                continue;
            };
            let sidecar = self.bucket_sidecar(bucket)?;
            for (index, def) in items.iter().enumerate() {
                let (id, value) = self.relation_value(def, sidecar.as_deref(), index)?;
                visit(&id, value)?;
            }
        }
        Ok(())
    }

    pub(crate) fn evidence(&self, evidence_id: &str) -> Result<Option<Value>> {
        let Some(overlay) = self.overlay()? else {
            return Ok(None);
        };
        Ok(overlay["evidence"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item["id"].as_str() == Some(evidence_id))
            })
            .cloned())
    }

    pub(crate) fn for_each_evidence<F>(&self, mut visit: F) -> Result<()>
    where
        F: FnMut(&str, Value) -> Result<()>,
    {
        let Some(overlay) = self.overlay()? else {
            return Ok(());
        };
        for item in overlay["evidence"].as_array().into_iter().flatten() {
            if let Some(id) = item["id"].as_str() {
                visit(id, item.clone())?;
            }
        }
        Ok(())
    }

    pub(crate) fn summaries(&self) -> &Value {
        &self.summaries
    }

    pub(crate) fn language_counts(&self) -> Vec<(String, u64)> {
        let Some(languages) = self.summaries["languages"].as_object() else {
            return Vec::new();
        };
        let mut counts: Vec<(String, u64)> = languages
            .iter()
            .map(|(key, value)| (key.clone(), value.as_u64().unwrap_or(0)))
            .collect();
        counts.sort();
        counts
    }

    pub(crate) fn relation_kinds(&self) -> std::collections::BTreeSet<String> {
        self.summaries["relation_kinds"]
            .as_object()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl Store {
    pub(crate) fn graph_reader(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<Arc<GraphReader>>> {
        let key = (project_id.to_string(), snapshot_id.to_string());
        if let Some(hit) = self.graph_readers.borrow().get(&key) {
            return Ok(Some(hit.clone()));
        }
        let row: Option<(String,)> = self
            .conn
            .query_row(
                "SELECT manifest_digest FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
                (project_id, snapshot_id),
                |row| Ok((row.get(0)?,)),
            )
            .ok();
        let Some((manifest_digest,)) = row else {
            return Ok(None);
        };
        let bytes = self.read_blob_bytes(&manifest_digest)?.ok_or_else(|| {
            CoreError::Storage(format!("graph manifest {manifest_digest} is missing"))
        })?;
        let manifest = artifact::gunzip_value(&bytes, "graph manifest")?;
        if manifest["manifest_version"].as_str() != Some(GRAPH_MANIFEST_V2) {
            return Ok(None);
        }
        let config_digest = manifest["config_digest"]
            .as_str()
            .ok_or_else(|| CoreError::Storage("graph manifest has no config_digest".into()))?
            .to_string();
        let reader = Arc::new(GraphReader {
            objects: self.root.join("objects"),
            cache: self.chunk_cache.clone(),
            project_id: project_id.to_string(),
            snapshot_id: snapshot_id.to_string(),
            config_digest,
            manifest_digest,
            entity_buckets: parse_buckets(&manifest, "entities"),
            relation_buckets: parse_buckets(&manifest, "relations"),
            overlay_digest: manifest["overlay"].as_str().map(str::to_string),
            summaries: manifest.get("summaries").cloned().unwrap_or(Value::Null),
        });
        self.graph_readers.borrow_mut().insert(key, reader.clone());
        Ok(Some(reader))
    }

    /// Read-cache counters for diagnostics/tests (bounded by max_bytes).
    pub fn graph_read_stats(&self) -> Result<Value> {
        self.graph_chunk_cache_stats()
    }

    pub(crate) fn query_column_strings(&self, sql: &str, project_id: &str) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map((project_id,), |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub(crate) fn query_json_values(&self, sql: &str, project_id: &str) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map((project_id,), |row| row.get::<_, String>(0))?;
        let mut values = Vec::new();
        for row in rows {
            if let Ok(value) = serde_json::from_str::<Value>(&row?) {
                values.push(value);
            }
        }
        Ok(values)
    }

    pub(crate) fn overlay_relations(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(
            "SELECT relation_id, payload_json, config_digest, source_id, target_id, kind, basis, resolution
             FROM relations WHERE project_id=?1 AND snapshot_id=?2 ORDER BY relation_id",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        let mut values = Vec::new();
        for row in rows {
            let (id, stored, config, source, target, kind, basis, resolution) = row?;
            values.push(super::payload::decode_relation_payload(
                project_id,
                snapshot_id,
                &id,
                &config,
                &source,
                &target,
                &kind,
                &basis,
                &resolution,
                &stored,
            )?);
        }
        Ok(values)
    }

    pub(crate) fn overlay_evidence(
        &self,
        project_id: &str,
        snapshot_id: &str,
        evidence_id: &str,
    ) -> Result<Option<Value>> {
        let row: Option<(String, String, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT payload_json, config_digest, kind, artifact_digest, coverage_json, freshness
                 FROM evidence WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3",
                (project_id, snapshot_id, evidence_id),
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .ok();
        row.map(|(stored, config, kind, artifact, coverage, freshness)| {
            super::payload::decode_evidence_payload(
                project_id,
                snapshot_id,
                evidence_id,
                &config,
                &kind,
                &artifact,
                &coverage,
                &freshness,
                &stored,
            )
        })
        .transpose()
    }

    pub(crate) fn graph_chunk_cache_stats(&self) -> Result<Value> {
        let cache = self
            .chunk_cache
            .lock()
            .map_err(|_| CoreError::Storage("chunk cache lock poisoned".into()))?;
        Ok(cache.stats())
    }

    pub fn set_chunk_cache_limit(&self, max_bytes: usize) -> Result<()> {
        let mut cache = self
            .chunk_cache
            .lock()
            .map_err(|_| CoreError::Storage("chunk cache lock poisoned".into()))?;
        cache.set_limit(max_bytes);
        Ok(())
    }
}

pub(crate) fn _keep_now_unix_referenced() -> i64 {
    now_unix()
}
