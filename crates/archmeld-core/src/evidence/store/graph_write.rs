// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Writer for version-2 graph segment manifests and their per-bucket chunks.

use super::graph::bucket_of;
use super::graph_reader::{
    bloom_build, bloom_keys_entity, bloom_keys_relation, bloom_to_hex, GRAPH_MANIFEST_V2,
};
use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

pub(crate) const GRAPH_MANIFEST_VERSION: &str = "1.0";

pub(crate) struct SegmentInput<'a> {
    pub project_id: &'a str,
    pub snapshot_id: &'a str,
    pub config_digest: &'a str,
    pub entities: &'a [Value],
    pub evidence: &'a [Value],
    pub relations: &'a [Value],
    pub diagnostics: &'a [Value],
}

fn put_blob_tx(
    tx: &rusqlite::Transaction<'_>,
    objects: &Path,
    bytes: &[u8],
    media_type: &str,
    artifact_kind: Option<&str>,
) -> Result<String> {
    super::put_blob_in_tx(tx, objects, bytes, media_type, artifact_kind)
}

fn gzip_value(value: &Value) -> Result<Vec<u8>> {
    let raw = hash::canonical_json(value)
        .map_err(|error| CoreError::Storage(format!("graph segment encode: {error}")))?;
    let mut encoder = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(raw.as_bytes())
        .map_err(|error| CoreError::Storage(format!("compress graph segment: {error}")))?;
    encoder
        .finish()
        .map_err(|error| CoreError::Storage(format!("compress graph segment: {error}")))
}

fn bump(map: &mut BTreeMap<String, u64>, key: &str) {
    if key.is_empty() {
        return;
    }
    *map.entry(key.to_string()).or_default() += 1;
}

pub(crate) fn write_segment_in_tx(
    tx: &rusqlite::Transaction<'_>,
    objects: &Path,
    input: &SegmentInput<'_>,
) -> Result<()> {
    let mut artifact_digests = Vec::new();
    let mut entity_buckets: BTreeMap<String, Vec<(String, Value, Value)>> = BTreeMap::new();
    let mut relation_buckets: BTreeMap<String, Vec<(String, Value, Value)>> = BTreeMap::new();
    let mut languages = BTreeMap::new();
    let mut entity_kinds = BTreeMap::new();
    let mut entity_roles = BTreeMap::new();
    let mut relation_kinds = BTreeMap::new();
    let mut resolutions = BTreeMap::new();
    for entity in input.entities {
        let id = entity["id"]
            .as_str()
            .ok_or_else(|| CoreError::Storage("segment entity has no id".into()))?
            .to_string();
        bump(&mut languages, entity["language"].as_str().unwrap_or(""));
        bump(&mut entity_kinds, entity["kind"].as_str().unwrap_or(""));
        bump(&mut entity_roles, entity["role"].as_str().unwrap_or(""));
        let bucket = entity["anchors"]
            .as_array()
            .and_then(|anchors| anchors.first())
            .and_then(|anchor| anchor["path"].as_str())
            .map(bucket_of)
            .unwrap_or_else(|| bucket_of(&id));
        let backend_refs = entity.get("backend_refs").cloned().unwrap_or_else(|| json!([]));
        let mut def = entity.clone();
        if let Some(object) = def.as_object_mut() {
            for key in ["project_id", "snapshot_id", "config_digest", "backend_refs"] {
                object.remove(key);
            }
        }
        entity_buckets
            .entry(bucket)
            .or_default()
            .push((id, def, backend_refs));
    }
    for relation in input.relations {
        let id = relation["id"]
            .as_str()
            .ok_or_else(|| CoreError::Storage("segment relation has no id".into()))?
            .to_string();
        bump(&mut relation_kinds, relation["kind"].as_str().unwrap_or(""));
        bump(&mut resolutions, relation["resolution"].as_str().unwrap_or(""));
        let bucket = relation["call_site"]["path"]
            .as_str()
            .map(bucket_of)
            .unwrap_or_else(|| bucket_of(&id));
        let evidence_ids = relation
            .get("evidence_ids")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let mut def = relation.clone();
        if let Some(object) = def.as_object_mut() {
            for key in ["project_id", "snapshot_id", "config_digest", "evidence_ids"] {
                object.remove(key);
            }
        }
        relation_buckets
            .entry(bucket)
            .or_default()
            .push((id, def, evidence_ids));
    }

    let mut manifest_entities = Vec::new();
    for (bucket, mut entries) in entity_buckets {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let count = entries.len() as i64;
        let sidecar: Vec<Value> = entries.iter().map(|(_, _, refs)| refs.clone()).collect();
        let sidecar_bytes = gzip_value(&Value::Array(sidecar))?;
        let sidecar_digest =
            put_blob_tx(tx, objects, &sidecar_bytes, "application/gzip", Some("graph_chunk"))?;
        artifact_digests.push(sidecar_digest.clone());
        let mut keys = Vec::new();
        for (id, def, refs) in &entries {
            keys.extend(bloom_keys_entity(
                id,
                def["qualified_name"].as_str().unwrap_or(""),
                Some(refs),
            ));
        }
        let bloom = bloom_to_hex(&bloom_build(&keys));
        let defs: Vec<Value> = entries.into_iter().map(|(_, def, _)| def).collect();
        let bytes = gzip_value(&Value::Array(defs))?;
        let digest =
            put_blob_tx(tx, objects, &bytes, "application/gzip", Some("graph_chunk"))?;
        artifact_digests.push(digest.clone());
        manifest_entities.push(json!({
            "bucket": bucket,
            "digest": digest,
            "sidecar": sidecar_digest,
            "count": count,
            "bloom": bloom,
        }));
    }

    let mut manifest_relations = Vec::new();
    for (bucket, mut entries) in relation_buckets {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let count = entries.len() as i64;
        let sidecar: Vec<Value> = entries
            .iter()
            .map(|(_, _, evidence_ids)| evidence_ids.clone())
            .collect();
        let sidecar_bytes = gzip_value(&Value::Array(sidecar))?;
        let sidecar_digest =
            put_blob_tx(tx, objects, &sidecar_bytes, "application/gzip", Some("graph_chunk"))?;
        artifact_digests.push(sidecar_digest.clone());
        let mut keys = Vec::new();
        for (id, def, _) in &entries {
            keys.extend(bloom_keys_relation(
                id,
                def["source_id"].as_str().unwrap_or(""),
                def["target_id"].as_str().unwrap_or(""),
            ));
        }
        let bloom = bloom_to_hex(&bloom_build(&keys));
        let defs: Vec<Value> = entries.into_iter().map(|(_, def, _)| def).collect();
        let bytes = gzip_value(&Value::Array(defs))?;
        let digest =
            put_blob_tx(tx, objects, &bytes, "application/gzip", Some("graph_chunk"))?;
        artifact_digests.push(digest.clone());
        manifest_relations.push(json!({
            "bucket": bucket,
            "digest": digest,
            "sidecar": sidecar_digest,
            "count": count,
            "bloom": bloom,
        }));
    }

    let mut evidence = input.evidence.to_vec();
    evidence.sort_by(|a, b| {
        a.get("id")
            .and_then(Value::as_str)
            .cmp(&b.get("id").and_then(Value::as_str))
    });
    let mut diagnostics = input.diagnostics.to_vec();
    diagnostics.sort_by(|a, b| {
        (
            a.get("sequence").and_then(Value::as_i64),
            a.get("ordinal").and_then(Value::as_i64),
        )
            .cmp(&(
                b.get("sequence").and_then(Value::as_i64),
                b.get("ordinal").and_then(Value::as_i64),
            ))
    });
    let overlay_value = json!({
        "version": GRAPH_MANIFEST_VERSION,
        "project_id": input.project_id,
        "snapshot_id": input.snapshot_id,
        "evidence": evidence,
        "diagnostics": diagnostics,
    });
    let overlay_bytes = gzip_value(&overlay_value)?;
    let overlay_digest =
        put_blob_tx(tx, objects, &overlay_bytes, "application/gzip", Some("graph_overlay"))?;
    artifact_digests.push(overlay_digest.clone());
    let summaries = json!({
        "languages": languages,
        "entity_kinds": entity_kinds,
        "entity_roles": entity_roles,
        "relation_kinds": relation_kinds,
        "resolutions": resolutions,
    });
    let manifest_value = json!({
        "version": GRAPH_MANIFEST_VERSION,
        "manifest_version": GRAPH_MANIFEST_V2,
        "project_id": input.project_id,
        "snapshot_id": input.snapshot_id,
        "config_digest": input.config_digest,
        "entities": manifest_entities,
        "relations": manifest_relations,
        "overlay": overlay_digest,
        "summaries": summaries,
    });
    let manifest_bytes = gzip_value(&manifest_value)?;
    let manifest_digest =
        put_blob_tx(tx, objects, &manifest_bytes, "application/gzip", Some("graph_manifest"))?;
    artifact_digests.push(manifest_digest.clone());
    for evidence_value in &evidence {
        if let Some(artifact) = evidence_value.get("artifact_digest").and_then(Value::as_str) {
            artifact_digests.push(artifact.to_string());
        }
    }
    artifact_digests.sort();
    artifact_digests.dedup();

    let entity_count = input.entities.len() as i64;
    let relation_count = input.relations.len() as i64;
    let evidence_count = input.evidence.len() as i64;
    let diagnostic_count = input.diagnostics.len() as i64;
    let relation_evidence_count = input
        .relations
        .iter()
        .map(|relation| {
            relation
                .get("evidence_ids")
                .and_then(Value::as_array)
                .map(|ids| ids.len() as i64)
                .unwrap_or(0)
        })
        .sum::<i64>();
    let backend_mapping_count = input
        .entities
        .iter()
        .map(|entity| {
            entity
                .get("backend_refs")
                .and_then(Value::as_array)
                .map(|refs| refs.len() as i64)
                .unwrap_or(0)
        })
        .sum::<i64>();
    tx.execute(
        "INSERT OR REPLACE INTO snapshot_graphs
         (project_id, snapshot_id, manifest_digest, entity_count, relation_count, evidence_count,
          diagnostic_count, relation_evidence_count, backend_mapping_count, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        (
            input.project_id,
            input.snapshot_id,
            &manifest_digest,
            entity_count,
            relation_count,
            evidence_count,
            diagnostic_count,
            relation_evidence_count,
            backend_mapping_count,
            super::now_unix(),
        ),
    )?;
    for digest in &artifact_digests {
        tx.execute(
            "INSERT OR IGNORE INTO artifact_refs (owner_type, owner_id, digest)
             VALUES ('snapshot', ?1, ?2)",
            (input.snapshot_id, digest),
        )?;
    }
    Ok(())
}
