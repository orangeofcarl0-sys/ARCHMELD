// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Compact stored payload representation for graph rows.
//!
//! Entity, relation and evidence rows already carry their identity, kind,
//! names and configuration in typed columns. The historical `payload_json`
//! stored a second copy of all those fields. New rows keep only the fields
//! that are not columns (anchors, evidence ids, locator, etc.) and rebuild the
//! complete contract object on read. Legacy full payloads are detected by the
//! top-level `id` field and returned unchanged.

use crate::error::{CoreError, Result};
use crate::hash;
use serde_json::{json, Value};

fn compact(payload_json: &str, duplicated: &[&str]) -> Result<String> {
    let mut value: Value = serde_json::from_str(payload_json)
        .map_err(|err| CoreError::Storage(format!("payload JSON is corrupt: {err}")))?;
    if let Some(object) = value.as_object_mut() {
        // Only compact a complete payload; a residual payload has no `id` and
        // is already compact.
        if object.contains_key("id") {
            for key in duplicated {
                object.remove(*key);
            }
        }
    }
    hash::canonical_json(&value)
        .map_err(|err| CoreError::Storage(format!("compact payload: {err}")))
}

pub(crate) fn compact_entity_payload(payload_json: &str) -> Result<String> {
    compact(
        payload_json,
        &[
            "id",
            "project_id",
            "snapshot_id",
            "config_digest",
            "kind",
            "language",
            "qualified_name",
            "external",
            "role",
        ],
    )
}

pub(crate) fn compact_relation_payload(payload_json: &str) -> Result<String> {
    compact(
        payload_json,
        &[
            "id",
            "project_id",
            "snapshot_id",
            "config_digest",
            "source_id",
            "target_id",
            "kind",
            "basis",
            "resolution",
        ],
    )
}

pub(crate) fn compact_evidence_payload(payload_json: &str) -> Result<String> {
    compact(
        payload_json,
        &[
            "id",
            "project_id",
            "snapshot_id",
            "config_digest",
            "kind",
            "artifact_digest",
            "coverage",
            "freshness",
        ],
    )
}

fn decode(stored: &str) -> Result<Value> {
    serde_json::from_str(stored)
        .map_err(|err| CoreError::Storage(format!("payload corrupt: {err}")))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_entity_payload(
    project_id: &str,
    snapshot_id: &str,
    entity_id: &str,
    config_digest: &str,
    kind: &str,
    language: &str,
    qualified_name: &str,
    external: i64,
    role: &str,
    stored: &str,
) -> Result<Value> {
    let value = decode(stored)?;
    if value.get("id").is_some() {
        return Ok(value);
    }
    let mut object = value.as_object().cloned().unwrap_or_default();
    object.insert("id".to_string(), json!(entity_id));
    object.insert("project_id".to_string(), json!(project_id));
    object.insert("snapshot_id".to_string(), json!(snapshot_id));
    object.insert("config_digest".to_string(), json!(config_digest));
    object.insert("kind".to_string(), json!(kind));
    object.insert("language".to_string(), json!(language));
    object.insert("qualified_name".to_string(), json!(qualified_name));
    object.insert("external".to_string(), json!(external != 0));
    object.insert("role".to_string(), json!(role));
    Ok(Value::Object(object))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_relation_payload(
    project_id: &str,
    snapshot_id: &str,
    relation_id: &str,
    config_digest: &str,
    source_id: &str,
    target_id: &str,
    kind: &str,
    basis: &str,
    resolution: &str,
    stored: &str,
) -> Result<Value> {
    let value = decode(stored)?;
    if value.get("id").is_some() {
        return Ok(value);
    }
    let mut object = value.as_object().cloned().unwrap_or_default();
    object.insert("id".to_string(), json!(relation_id));
    object.insert("project_id".to_string(), json!(project_id));
    object.insert("snapshot_id".to_string(), json!(snapshot_id));
    object.insert("config_digest".to_string(), json!(config_digest));
    object.insert("source_id".to_string(), json!(source_id));
    object.insert("target_id".to_string(), json!(target_id));
    object.insert("kind".to_string(), json!(kind));
    object.insert("basis".to_string(), json!(basis));
    object.insert("resolution".to_string(), json!(resolution));
    Ok(Value::Object(object))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_evidence_payload(
    project_id: &str,
    snapshot_id: &str,
    evidence_id: &str,
    config_digest: &str,
    kind: &str,
    artifact_digest: &str,
    coverage_json: &str,
    freshness: &str,
    stored: &str,
) -> Result<Value> {
    let value = decode(stored)?;
    if value.get("id").is_some() {
        return Ok(value);
    }
    let coverage: Value = serde_json::from_str(coverage_json)
        .map_err(|err| CoreError::Storage(format!("evidence coverage corrupt: {err}")))?;
    let mut object = value.as_object().cloned().unwrap_or_default();
    object.insert("id".to_string(), json!(evidence_id));
    object.insert("project_id".to_string(), json!(project_id));
    object.insert("snapshot_id".to_string(), json!(snapshot_id));
    object.insert("config_digest".to_string(), json!(config_digest));
    object.insert("kind".to_string(), json!(kind));
    object.insert("artifact_digest".to_string(), json!(artifact_digest));
    object.insert("coverage".to_string(), coverage);
    object.insert("freshness".to_string(), json!(freshness));
    Ok(Value::Object(object))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_entity_roundtrips_and_drops_duplicate_columns() {
        let original = json!({
            "id": "syn.abc",
            "project_id": "project.test",
            "snapshot_id": "sha256:snap",
            "config_digest": "sha256:cfg",
            "kind": "symbol",
            "language": "python",
            "qualified_name": "src/a.py::a",
            "anchors": [{"path": "src/a.py", "blob_digest": "sha256:blob"}],
            "external": false,
            "role": "source",
            "backend_refs": [{"adapter_id": "codegraph", "run_id": "run.1", "backend_id": "7"}],
        });
        let compact = compact_entity_payload(&original.to_string()).unwrap();
        assert!(compact.len() < original.to_string().len());
        assert!(!compact.contains("\"project_id\""));
        let decoded = decode_entity_payload(
            "project.test",
            "sha256:snap",
            "syn.abc",
            "sha256:cfg",
            "symbol",
            "python",
            "src/a.py::a",
            0,
            "source",
            &compact,
        )
        .unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn compact_relation_and_evidence_roundtrip() {
        let relation = json!({
            "id": "rel.abc",
            "project_id": "project.test",
            "snapshot_id": "sha256:snap",
            "config_digest": "sha256:cfg",
            "source_id": "syn.a",
            "target_id": "syn.b",
            "kind": "static_call_candidate",
            "basis": "syntax",
            "evidence_ids": ["evidence.1"],
            "conditions": ["syntax-only"],
            "resolution": "candidate",
            "call_site": {"path": "src/a.py", "line": 3, "column": null},
            "occurrences": 1,
            "producer_resolution": "name_match",
            "evidence_scope": "site",
        });
        let compact = compact_relation_payload(&relation.to_string()).unwrap();
        let decoded = decode_relation_payload(
            "project.test",
            "sha256:snap",
            "rel.abc",
            "sha256:cfg",
            "syn.a",
            "syn.b",
            "static_call_candidate",
            "syntax",
            "candidate",
            &compact,
        )
        .unwrap();
        assert_eq!(decoded, relation);

        let evidence = json!({
            "id": "evidence.1",
            "project_id": "project.test",
            "snapshot_id": "sha256:snap",
            "config_digest": "sha256:cfg",
            "kind": "syntax",
            "producer": {"name": "codegraph", "version": "1", "source_ref": "x", "run_id": "run.1"},
            "artifact_digest": "sha256:artifact",
            "locator": "archmeld-export-v1",
            "source_anchor": null,
            "scenario_id": null,
            "runtime_run_id": null,
            "coverage": {"state": "complete"},
            "freshness": "current",
            "scenario": null,
        });
        let compact = compact_evidence_payload(&evidence.to_string()).unwrap();
        assert!(!compact.contains("coverage"));
        let decoded = decode_evidence_payload(
            "project.test",
            "sha256:snap",
            "evidence.1",
            "sha256:cfg",
            "syntax",
            "sha256:artifact",
            "{\"state\":\"complete\"}",
            "current",
            &compact,
        )
        .unwrap();
        assert_eq!(decoded, evidence);
    }

    #[test]
    fn legacy_full_payload_is_returned_unchanged() {
        let legacy = json!({
            "id": "syn.legacy",
            "project_id": "p",
            "snapshot_id": "s",
            "config_digest": "c",
            "kind": "symbol",
            "language": "rust",
            "qualified_name": "f",
            "anchors": [],
            "external": false,
            "backend_refs": [],
            "role": "source",
        });
        let decoded = decode_entity_payload(
            "p",
            "s",
            "syn.legacy",
            "c",
            "symbol",
            "rust",
            "f",
            0,
            "source",
            &legacy.to_string(),
        )
        .unwrap();
        assert_eq!(decoded, legacy);
    }
}
