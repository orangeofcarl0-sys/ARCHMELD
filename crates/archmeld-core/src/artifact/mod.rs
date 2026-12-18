// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Artifact kernel: typed descriptors and versioned chunked manifests.
//!
//! Every persisted artifact class in the system is described here: its
//! lifecycle class, storage representation, owner/ref convention, default
//! retention, and accounting bucket. New producers must register their kind
//! and reuse the deterministic gzip/chunk helpers so identical content is
//! stored once and can be inspected by the same registry-driven status and
//! maintenance paths.

use crate::error::{CoreError, Result};
use crate::hash;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};

pub mod chunking;
pub const MANIFEST_SCHEMA: &str = "artifact-manifest-v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactClass {
    /// Immutable evidence/source bytes that cannot be reconstructed.
    Authority,
    /// Rebuildable query view/index/cache; never authority for history.
    DerivedIndex,
    /// Short-lived working tree or temporary output owned by an operation.
    WorkingCopy,
    /// Explicit user/operator output (reports, audit exports).
    ExternalOutput,
    /// Backup/restore bundle.
    Backup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactCodec {
    Raw,
    Gzip,
}

#[derive(Debug, Clone)]
pub struct ArtifactDescriptor {
    pub kind: &'static str,
    pub class: ArtifactClass,
    pub media_type: &'static str,
    pub codec: ArtifactCodec,
    pub rebuildable: bool,
    pub owner_type: Option<&'static str>,
    pub default_ttl_days: Option<u32>,
    pub accounting_bucket: &'static str,
}

const DESCRIPTORS: &[ArtifactDescriptor] = &[
    ArtifactDescriptor {
        kind: "source_blob",
        class: ArtifactClass::Authority,
        media_type: "text/plain",
        codec: ArtifactCodec::Raw,
        rebuildable: false,
        owner_type: Some("files"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "snapshot_manifest",
        class: ArtifactClass::Authority,
        media_type: "application/json",
        codec: ArtifactCodec::Gzip,
        rebuildable: false,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "snapshot_file_index",
        class: ArtifactClass::DerivedIndex,
        media_type: "application/json",
        codec: ArtifactCodec::Gzip,
        rebuildable: true,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "state_db",
    },
    ArtifactDescriptor {
        kind: "graph_manifest",
        class: ArtifactClass::DerivedIndex,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: true,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "graph_chunk",
        class: ArtifactClass::DerivedIndex,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: true,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "graph_overlay",
        class: ArtifactClass::Authority,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: false,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "runtime_trace_manifest",
        class: ArtifactClass::Authority,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: false,
        owner_type: Some("runtime"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "runtime_chunk",
        class: ArtifactClass::DerivedIndex,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: true,
        owner_type: Some("runtime"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "runtime_native",
        class: ArtifactClass::Authority,
        media_type: "application/octet-stream",
        codec: ArtifactCodec::Raw,
        rebuildable: false,
        owner_type: Some("runtime_native"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "export_proof",
        class: ArtifactClass::Authority,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: false,
        owner_type: Some("snapshot"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "export_chunk",
        class: ArtifactClass::Authority,
        media_type: "application/gzip",
        codec: ArtifactCodec::Gzip,
        rebuildable: false,
        owner_type: Some("evidence"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "evidence_artifact",
        class: ArtifactClass::Authority,
        media_type: "application/octet-stream",
        codec: ArtifactCodec::Raw,
        rebuildable: false,
        owner_type: Some("evidence"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "verification_artifact",
        class: ArtifactClass::Authority,
        media_type: "application/octet-stream",
        codec: ArtifactCodec::Raw,
        rebuildable: false,
        owner_type: Some("evidence"),
        default_ttl_days: None,
        accounting_bucket: "objects",
    },
    ArtifactDescriptor {
        kind: "report_bundle",
        class: ArtifactClass::ExternalOutput,
        media_type: "application/json",
        codec: ArtifactCodec::Raw,
        rebuildable: true,
        owner_type: None,
        default_ttl_days: None,
        accounting_bucket: "exports",
    },
    ArtifactDescriptor {
        kind: "backup_bundle",
        class: ArtifactClass::Backup,
        media_type: "application/octet-stream",
        codec: ArtifactCodec::Raw,
        rebuildable: true,
        owner_type: None,
        default_ttl_days: None,
        accounting_bucket: "backups",
    },
    ArtifactDescriptor {
        kind: "audit_export",
        class: ArtifactClass::ExternalOutput,
        media_type: "application/x-ndjson",
        codec: ArtifactCodec::Raw,
        rebuildable: true,
        owner_type: None,
        default_ttl_days: Some(365),
        accounting_bucket: "exports",
    },
    ArtifactDescriptor {
        kind: "working_copy",
        class: ArtifactClass::WorkingCopy,
        media_type: "inode/directory",
        codec: ArtifactCodec::Raw,
        rebuildable: true,
        owner_type: Some("working_copy"),
        default_ttl_days: Some(7),
        accounting_bucket: "working_copies",
    },
    ArtifactDescriptor {
        kind: "helper_cache",
        class: ArtifactClass::DerivedIndex,
        media_type: "inode/directory",
        codec: ArtifactCodec::Raw,
        rebuildable: true,
        owner_type: None,
        default_ttl_days: Some(14),
        accounting_bucket: "index_graph",
    },
];

pub fn descriptor(kind: &str) -> Option<&'static ArtifactDescriptor> {
    DESCRIPTORS.iter().find(|item| item.kind == kind)
}

pub fn descriptors() -> &'static [ArtifactDescriptor] {
    DESCRIPTORS
}

/// Kinds whose CAS blob is a versioned `ArtifactManifest`; GC expands their
/// child chunks/indexes from the manifest body.
pub fn is_manifest_kind(kind: &str) -> bool {
    matches!(
        kind,
        "snapshot_manifest" | "graph_manifest" | "runtime_trace_manifest" | "export_proof"
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChunkRef {
    pub index: u64,
    pub digest: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IndexRef {
    pub digest: String,
    pub format: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArtifactManifest {
    pub schema: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    pub total_bytes: u64,
    #[serde(default)]
    pub chunks: Vec<ChunkRef>,
    #[serde(default)]
    pub indexes: BTreeMap<String, IndexRef>,
    #[serde(default)]
    pub summaries: Value,
}

impl ArtifactManifest {
    pub fn new(kind: &str, total_bytes: u64) -> Self {
        Self {
            schema: MANIFEST_SCHEMA.to_string(),
            kind: kind.to_string(),
            content_digest: None,
            total_bytes,
            chunks: Vec::new(),
            indexes: BTreeMap::new(),
            summaries: Value::Null,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(CoreError::Storage(format!(
                "unsupported artifact manifest schema {}",
                self.schema
            )));
        }
        if descriptor(&self.kind).is_none() {
            return Err(CoreError::Storage(format!(
                "unregistered artifact kind {} in manifest",
                self.kind
            )));
        }
        for chunk in &self.chunks {
            if !chunk.digest.starts_with("sha256:") {
                return Err(CoreError::Storage(format!(
                    "manifest chunk {} has a non-digest reference",
                    chunk.index
                )));
            }
        }
        Ok(())
    }
}

/// Deterministic gzip (zero mtime, default compression). Reused by graph,
/// runtime and export artifacts so identical content yields identical digests.
pub(crate) fn gzip_deterministic(raw: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(raw)
        .map_err(|error| CoreError::Storage(format!("compress artifact: {error}")))?;
    encoder
        .finish()
        .map_err(|error| CoreError::Storage(format!("compress artifact: {error}")))
}

pub(crate) fn gunzip_bytes(bytes: &[u8], label: &str) -> Result<Vec<u8>> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut output = Vec::new();
    decoder
        .read_to_end(&mut output)
        .map_err(|error| CoreError::Storage(format!("decompress {label}: {error}")))?;
    Ok(output)
}

pub(crate) fn gunzip_value(bytes: &[u8], label: &str) -> Result<Value> {
    let raw = gunzip_bytes(bytes, label)?;
    serde_json::from_slice(&raw)
        .map_err(|error| CoreError::Storage(format!("parse {label}: {error}")))
}

pub(crate) fn parse_compressed_or_plain_json(bytes: &[u8], label: &str) -> Result<Value> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        gunzip_value(bytes, label)
    } else {
        serde_json::from_slice(bytes)
            .map_err(|error| CoreError::Storage(format!("parse {label}: {error}")))
    }
}

pub(crate) fn manifest_bytes(manifest: &ArtifactManifest) -> Result<Vec<u8>> {
    manifest.validate()?;
    let canonical = hash::canonical_json(
        &serde_json::to_value(manifest)
            .map_err(|error| CoreError::Storage(format!("manifest encode: {error}")))?,
    )
    .map_err(|error| CoreError::Storage(format!("manifest canonical JSON: {error}")))?;
    gzip_deterministic(canonical.as_bytes())
}

pub(crate) fn parse_manifest(bytes: &[u8], gzip: bool) -> Result<ArtifactManifest> {
    let raw = if gzip {
        gunzip_bytes(bytes, "artifact manifest")?
    } else {
        bytes.to_vec()
    };
    let manifest: ArtifactManifest = serde_json::from_slice(&raw)
        .map_err(|error| CoreError::Storage(format!("manifest parse: {error}")))?;
    manifest.validate()?;
    Ok(manifest)
}

/// True when a state-root directory/file name is accounted for by the
/// registry or the SQLite ledger itself. Used by `storage status` to expose
/// unclassified bytes instead of silently ignoring new producers.
pub fn is_known_state_entry(name: &str) -> bool {
    matches!(
        name,
        "state.sqlite3"
            | "state.sqlite3-wal"
            | "state.sqlite3-shm"
            | "objects"
            | "index-work"
            | "index-work-tmp"
            | "index-graph"
            | "codegraph"
            | "index-runs"
            | "exports"
            | "staging"
            | "verify-sandboxes"
            | "scenario-sandboxes"
            | "backups"
            | "workspaces"
            | "sessions"
            | "migration.json"
            | ".maintenance.lock"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registry_is_unique_and_complete() {
        let mut kinds = std::collections::BTreeSet::new();
        for item in descriptors() {
            assert!(kinds.insert(item.kind), "duplicate kind {}", item.kind);
            assert!(!item.accounting_bucket.is_empty());
        }
        assert!(descriptor("snapshot_manifest").is_some());
        assert!(descriptor("graph_chunk").is_some());
        assert!(descriptor("working_copy").is_some());
        assert!(descriptor("export_chunk").is_some());
    }

    #[test]
    fn registry_kinds_are_documented() {
        let storage_map = include_str!(
            "../../../../docs/archmeld/contracts/STORAGE_AND_TRANSACTION_MAP.md"
        );
        for item in descriptors() {
            assert!(
                storage_map.contains(item.kind),
                "artifact kind {} is missing from the storage contract",
                item.kind
            );
        }
    }

    #[test]
    fn manifest_codec_is_deterministic_and_validated() {
        let mut manifest = ArtifactManifest::new("graph_manifest", 7);
        manifest.chunks.push(ChunkRef {
            index: 0,
            digest: "sha256:abc".to_string(),
            size: 7,
            count: Some(1),
            offset: Some(0),
        });
        manifest.summaries = json!({"entity_count": 1});
        let first = manifest_bytes(&manifest).unwrap();
        let second = manifest_bytes(&manifest).unwrap();
        assert_eq!(first, second);
        let parsed = parse_manifest(&first, true).unwrap();
        assert_eq!(parsed, manifest);
    }
}
