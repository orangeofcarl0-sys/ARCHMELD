// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Content-addressed snapshot graph segments.
//!
//! A published snapshot's base graph is stored as gzip JSON chunks in the CAS
//! instead of one full copy of every entity/relation row per snapshot.
//! Entities are bucketed by a hash prefix of their stable id, sorted, and
//! normalized (project/snapshot/config and per-run provenance are removed), so
//! unchanged buckets produce byte-identical chunk blobs across snapshots and
//! deduplicate by digest. Relations use the same scheme and keep their
//! per-snapshot evidence ids in the snapshot overlay. Later imports and runtime
//! traces write only their delta as ordinary rows; the loader merges the base
//! segment with those overlay rows.

use super::payload;
use super::Store;
use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

pub(crate) use super::graph_write::{write_segment_in_tx, SegmentInput};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const GRAPH_MANIFEST_VERSION: &str = "1.0";

#[derive(Debug, Default)]
pub(crate) struct GraphSnapshot {
    pub entities: BTreeMap<String, Value>,
    pub relations: BTreeMap<String, Value>,
    pub evidence: BTreeMap<String, Value>,
    pub diagnostics_count: u64,
    pub relation_evidence_count: u64,
    pub backend_mapping_count: u64,
    pub backend_mappings: BTreeMap<(String, String, String), String>,
}

fn gzip_bytes(raw: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(raw)
        .map_err(|error| CoreError::Storage(format!("compress graph segment: {error}")))?;
    encoder
        .finish()
        .map_err(|error| CoreError::Storage(format!("compress graph segment: {error}")))
}

fn gunzip_value(bytes: &[u8], label: &str) -> Result<Value> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut text = String::new();
    decoder
        .read_to_string(&mut text)
        .map_err(|error| CoreError::Storage(format!("decompress {label}: {error}")))?;
    serde_json::from_str(&text)
        .map_err(|error| CoreError::Storage(format!("parse {label}: {error}")))
}

pub(crate) fn bucket_of(id: &str) -> String {
    let digest = hash::digest_bytes(id.as_bytes());
    let hex = digest.strip_prefix("sha256:").unwrap_or(&digest);
    hex[..2.min(hex.len())].to_string()
}

fn read_segment_value(store: &Store, digest: &str, label: &str) -> Result<Value> {
    let bytes = store.read_blob_bytes(digest)?.ok_or_else(|| {
        CoreError::Storage(format!("graph {label} blob {digest} is missing from CAS"))
    })?;
    gunzip_value(&bytes, label)
}

fn insert_entity_from_def(
    def: Value,
    project_id: &str,
    snapshot_id: &str,
    config_digest: &str,
    backend_refs: Value,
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
    object.insert("project_id".to_string(), json!(project_id));
    object.insert("snapshot_id".to_string(), json!(snapshot_id));
    object.insert("config_digest".to_string(), json!(config_digest));
    object.insert("backend_refs".to_string(), backend_refs);
    Ok((id, Value::Object(object)))
}

fn insert_relation_from_def(
    def: Value,
    project_id: &str,
    snapshot_id: &str,
    config_digest: &str,
    evidence_ids: Value,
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
    object.insert("project_id".to_string(), json!(project_id));
    object.insert("snapshot_id".to_string(), json!(snapshot_id));
    object.insert("config_digest".to_string(), json!(config_digest));
    object.insert("evidence_ids".to_string(), evidence_ids);
    Ok((id, Value::Object(object)))
}

fn load_segment_graph(store: &Store, project_id: &str, snapshot_id: &str) -> Result<GraphSnapshot> {
    let row: Option<(String, i64, i64, i64, i64, i64, i64)> = store
        .conn
        .query_row(
            "SELECT manifest_digest, entity_count, relation_count, evidence_count,
                    diagnostic_count, relation_evidence_count, backend_mapping_count
             FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
            (project_id, snapshot_id),
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .ok();
    let Some((
        manifest_digest,
        _entity_count,
        _relation_count,
        _evidence_count,
        base_diagnostics,
        base_relation_evidence,
        base_backend_mappings,
    )) = row
    else {
        return Ok(GraphSnapshot::default());
    };

    let manifest = read_segment_value(store, &manifest_digest, "manifest")?;
    let manifest_object = manifest
        .as_object()
        .ok_or_else(|| CoreError::Storage("graph manifest is not an object".into()))?;
    let config_digest = manifest_object
        .get("config_digest")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::Storage("graph manifest has no config_digest".into()))?
        .to_string();
    let overlay_digest = manifest_object
        .get("overlay")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::Storage("graph manifest has no overlay digest".into()))?;
    let overlay = read_segment_value(store, overlay_digest, "overlay")?;

    let manifest_version = manifest_object
        .get("manifest_version")
        .and_then(Value::as_str)
        .unwrap_or("1.0");
    let mut graph = GraphSnapshot::default();
    for (kind, target) in [("entities", 0), ("relations", 1)] {
        let Some(buckets) = manifest_object.get(kind).and_then(Value::as_array) else {
            continue;
        };
        let overlay_map = overlay
            .get(if target == 0 {
                "entity_backend_refs"
            } else {
                "relation_evidence"
            })
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for entry in buckets {
            let bucket = entry["bucket"]
                .as_str()
                .ok_or_else(|| CoreError::Storage(format!("graph {kind} bucket has no name")))?;
            let digest = entry["digest"]
                .as_str()
                .ok_or_else(|| CoreError::Storage(format!("graph {kind} bucket has no digest")))?;
            let expected = entry["count"].as_u64().unwrap_or(0) as usize;
            let defs = read_segment_value(store, digest, kind)?;
            let defs = defs
                .as_array()
                .ok_or_else(|| CoreError::Storage(format!("graph {kind} chunk is not an array")))?;
            if defs.len() != expected {
                return Err(CoreError::Storage(format!(
                    "graph {kind} bucket {bucket} has {} entries, manifest says {expected}",
                    defs.len()
                )));
            }
            let sidecar = if manifest_version == super::graph_reader::GRAPH_MANIFEST_V2 {
                match entry["sidecar"].as_str() {
                    Some(sidecar_digest) => read_segment_value(store, sidecar_digest, "sidecar")?
                        .as_array()
                        .cloned()
                        .unwrap_or_default(),
                    None => Vec::new(),
                }
            } else {
                overlay_map
                    .get(bucket)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            };
            if sidecar.len() != defs.len() {
                return Err(CoreError::Storage(format!(
                    "graph {kind} bucket {bucket} provenance length {} does not match {}",
                    sidecar.len(),
                    defs.len()
                )));
            }
            for (index, def) in defs.iter().cloned().enumerate() {
                if target == 0 {
                    let (id, value) = insert_entity_from_def(
                        def,
                        project_id,
                        snapshot_id,
                        &config_digest,
                        sidecar.get(index).cloned().unwrap_or_else(|| json!([])),
                    )?;
                    graph.entities.insert(id, value);
                } else {
                    let (id, value) = insert_relation_from_def(
                        def,
                        project_id,
                        snapshot_id,
                        &config_digest,
                        sidecar.get(index).cloned().unwrap_or_else(|| json!([])),
                    )?;
                    graph.relations.insert(id, value);
                }
            }
        }
    }

    if let Some(items) = overlay.get("evidence").and_then(Value::as_array) {
        for item in items {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                graph.evidence.insert(id.to_string(), item.clone());
            }
        }
    }
    let overlay_diagnostics = overlay
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0) as u64;

    // Overlay rows written by later imports or runtime traces live in the
    // ordinary relational tables and are merged on top of the base segment.
    load_overlay_rows(store, project_id, snapshot_id, &mut graph)?;

    let _ = overlay_diagnostics;
    graph.diagnostics_count =
        base_diagnostics.max(0) as u64 + graph.diagnostics_count;
    graph.relation_evidence_count =
        base_relation_evidence.max(0) as u64 + graph.relation_evidence_count;
    let _ = base_backend_mappings;
    graph.backend_mapping_count = graph.backend_mappings.len() as u64;
    Ok(graph)
}

fn load_overlay_rows(
    store: &Store,
    project_id: &str,
    snapshot_id: &str,
    graph: &mut GraphSnapshot,
) -> Result<()> {
    {
        let mut statement = store.conn.prepare(
            "SELECT entity_id, payload_json, config_digest, kind, language, qualified_name, external, role
             FROM entities WHERE project_id=?1 AND snapshot_id=?2",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        for row in rows {
            let (id, stored, config, kind, language, name, external, role) = row?;
            let value = payload::decode_entity_payload(
                project_id,
                snapshot_id,
                &id,
                &config,
                &kind,
                &language,
                &name,
                external,
                &role,
                &stored,
            )?;
            graph.entities.insert(id, value);
        }
    }
    {
        let mut statement = store.conn.prepare(
            "SELECT relation_id, payload_json, config_digest, source_id, target_id, kind, basis, resolution
             FROM relations WHERE project_id=?1 AND snapshot_id=?2",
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
        for row in rows {
            let (id, stored, config, source, target, kind, basis, resolution) = row?;
            let value = payload::decode_relation_payload(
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
            )?;
            graph.relations.insert(id, value);
        }
    }
    {
        let mut statement = store.conn.prepare(
            "SELECT evidence_id, payload_json, config_digest, kind, artifact_digest, coverage_json, freshness
             FROM evidence WHERE project_id=?1 AND snapshot_id=?2",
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
            ))
        })?;
        for row in rows {
            let (id, stored, config, kind, artifact, coverage, freshness) = row?;
            let value = payload::decode_evidence_payload(
                project_id,
                snapshot_id,
                &id,
                &config,
                &kind,
                &artifact,
                &coverage,
                &freshness,
                &stored,
            )?;
            graph.evidence.insert(id, value);
        }
    }
    graph.diagnostics_count += store.conn.query_row(
        "SELECT COUNT(*) FROM diagnostics WHERE project_id=?1 AND snapshot_id=?2",
        (project_id, snapshot_id),
        |row| row.get::<_, i64>(0),
    )? as u64;
    graph.relation_evidence_count += store.conn.query_row(
        "SELECT COUNT(*) FROM relation_evidence WHERE project_id=?1 AND snapshot_id=?2",
        (project_id, snapshot_id),
        |row| row.get::<_, i64>(0),
    )? as u64;
    let mut statement = store.conn.prepare(
        "SELECT adapter_id, run_id, backend_id, entity_id FROM backend_mappings
         WHERE project_id=?1 AND snapshot_id=?2",
    )?;
    let rows = statement.query_map((project_id, snapshot_id), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (adapter, run, backend, entity) = row?;
        graph
            .backend_mappings
            .insert((adapter, run, backend), entity);
    }
    // Derive mappings from entity backend_refs as well; the table is the
    // authority for legacy rows, so only insert when absent.
    for (entity_id, entity) in &graph.entities {
        if let Some(refs) = entity.get("backend_refs").and_then(Value::as_array) {
            for item in refs {
                let Some(adapter) = item.get("adapter_id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(run) = item.get("run_id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(backend) = item.get("backend_id").and_then(Value::as_str) else {
                    continue;
                };
                graph
                    .backend_mappings
                    .entry((adapter.to_string(), run.to_string(), backend.to_string()))
                    .or_insert_with(|| entity_id.clone());
            }
        }
    }
    Ok(())
}

impl Store {
    /// Return the cached segment-backed graph for a snapshot, or `None` for a
    /// legacy snapshot whose rows live entirely in the relational tables.
    pub(crate) fn graph_snapshot(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<Arc<GraphSnapshot>>> {
        let key = (project_id.to_string(), snapshot_id.to_string());
        if let Some(hit) = self.graph_cache.borrow().get(&key) {
            return Ok(Some(hit.clone()));
        }
        let exists: i64 = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2)",
            (project_id, snapshot_id),
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Ok(None);
        }
        let graph = Arc::new(load_segment_graph(self, project_id, snapshot_id)?);
        self.graph_cache
            .borrow_mut()
            .insert(key, graph.clone());
        Ok(Some(graph))
    }

    pub(crate) fn invalidate_graph_cache(&self) {
        self.graph_cache.borrow_mut().clear();
        self.graph_readers.borrow_mut().clear();
    }

    pub(crate) fn snapshot_graph_counts(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<(i64, i64, i64, i64, i64, i64)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT entity_count, relation_count, evidence_count, diagnostic_count,
                        relation_evidence_count, backend_mapping_count
                 FROM snapshot_graphs WHERE project_id=?1 AND snapshot_id=?2",
                (project_id, snapshot_id),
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
            .ok())
    }
}
