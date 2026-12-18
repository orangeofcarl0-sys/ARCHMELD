// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Version-2 runtime trace manifests: builders for new imports and the lazy
//! reader used by timeline/summary projections.

use super::chunks::{encode_metric_chunk, encode_span_chunk, gzip_json};
use super::*;
use crate::artifact::{self, ArtifactManifest, ChunkRef};

pub(super) const RUNTIME_MANIFEST_FORMAT: &str = "manifest-v2";
pub(super) const RUNTIME_MANIFEST_KIND: &str = "runtime_trace_manifest";
const METRIC_CHUNK_SAMPLES: usize = 4096;
const SPAN_CHUNK_SIZE: usize = 1024;
const LINK_CHUNK_SIZE: usize = 1024;

pub(super) struct BuiltRuntimeManifest {
    pub manifest_bytes: Vec<u8>,
    pub digest: String,
    pub pending_chunks: Vec<Vec<u8>>,
}

fn push_manifest_chunk(
    manifest: &mut ArtifactManifest,
    pending: &mut Vec<Vec<u8>>,
    compressed: Vec<u8>,
    raw_size: u64,
    count: u64,
) -> ChunkRef {
    let digest = hash::digest_bytes(&compressed);
    let index = manifest.chunks.len() as u64;
    pending.push(compressed);
    let chunk = ChunkRef {
        index,
        digest,
        size: raw_size,
        count: Some(count),
        offset: None,
    };
    manifest.chunks.push(chunk.clone());
    chunk
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_runtime_manifest(
    project_id: &str,
    run_id: &str,
    config_digest: &str,
    spans: &BTreeMap<String, RawSpan>,
    links: &[RawLink],
    metrics: &[RawMetric],
    domains_value: &[Value],
    clock_kind: &str,
    origin_ns: &str,
    capture: &Value,
    causal: &Value,
    lossy: bool,
    loss_notes: &[String],
    raw_size: usize,
    raw_digest: &str,
) -> Result<BuiltRuntimeManifest> {
    let mut manifest = ArtifactManifest::new(RUNTIME_MANIFEST_KIND, raw_size as u64);
    manifest.content_digest = Some(raw_digest.to_string());
    let mut pending_chunks: Vec<Vec<u8>> = Vec::new();
    let mut span_sections: Vec<Value> = Vec::new();
    let mut link_sections: Vec<Value> = Vec::new();
    let mut metric_sections: Vec<Value> = Vec::new();

    let span_list: Vec<&RawSpan> = spans.values().collect();
    for (chunk_index, chunk) in span_list.chunks(SPAN_CHUNK_SIZE).enumerate() {
        let (compressed, raw_size) = encode_span_chunk(chunk)?;
        let first_seq = (chunk_index * SPAN_CHUNK_SIZE) as u64;
        let count = chunk.len() as u64;
        let mut min_start = u128::MAX;
        let mut max_end = 0u128;
        for span in chunk {
            let start = span
                .start_ns
                .parse::<u128>()
                .map_err(|_| CoreError::Storage("bad span start_ns in chunk".into()))?;
            let end = span
                .end_ns
                .parse::<u128>()
                .map_err(|_| CoreError::Storage("bad span end_ns in chunk".into()))?;
            min_start = min_start.min(start);
            max_end = max_end.max(end);
        }
        let reference = push_manifest_chunk(
            &mut manifest,
            &mut pending_chunks,
            compressed,
            raw_size,
            count,
        );
        span_sections.push(json!({
            "index": reference.index,
            "digest": reference.digest,
            "count": count,
            "first_seq": first_seq,
            "raw_size": raw_size,
            "min_start_ns": min_start.to_string(),
            "max_end_ns": max_end.to_string(),
        }));
    }

    let mut metric_samples_total = 0u64;
    let mut state_interval_total = 0u64;
    let mut metric_chunk_total = 0u64;
    for metric in metrics {
        let mut chunks_json = Vec::new();
        for (chunk_index, chunk) in metric.samples.chunks(METRIC_CHUNK_SAMPLES).enumerate() {
            let (compressed, raw_size) = encode_metric_chunk(chunk)?;
            let first_seq = (chunk_index * METRIC_CHUNK_SAMPLES) as u64;
            let count = chunk.len() as u64;
            let mut min_start = u128::MAX;
            let mut max_end = 0u128;
            for sample in chunk {
                let start = sample
                    .start_ns
                    .parse::<u128>()
                    .map_err(|_| CoreError::Storage("bad metric start_ns in chunk".into()))?;
                let end = match &sample.end_ns {
                    Some(end) => end
                        .parse::<u128>()
                        .map_err(|_| CoreError::Storage("bad metric end_ns in chunk".into()))?,
                    None => start,
                };
                min_start = min_start.min(start);
                max_end = max_end.max(end);
            }
            let reference = push_manifest_chunk(
                &mut manifest,
                &mut pending_chunks,
                compressed,
                raw_size,
                count,
            );
            metric_samples_total += count;
            if metric.kind == "state" {
                state_interval_total += count;
            }
            metric_chunk_total += 1;
            chunks_json.push(json!({
                "index": reference.index,
                "digest": reference.digest,
                "count": count,
                "first_seq": first_seq,
                "raw_size": raw_size,
                "min_start_ns": min_start.to_string(),
                "max_end_ns": max_end.to_string(),
            }));
        }
        metric_sections.push(json!({
            "metric_id": metric.metric_id,
            "kind": metric.kind,
            "chunks": chunks_json,
        }));
    }

    let mut link_records: Vec<(
        String,
        String,
        String,
        String,
        Option<String>,
        bool,
        String,
    )> = links
        .iter()
        .map(|link| {
            let cross_clock = span_clock(spans, &link.source_span_id)
                != span_clock(spans, &link.target_span_id);
            (
                link.link_id.clone(),
                link.source_span_id.clone(),
                link.target_span_id.clone(),
                link.kind.clone(),
                link.correlation_id.clone(),
                cross_clock,
                serde_json::to_string(&link.attributes).unwrap_or_else(|_| "{}".to_string()),
            )
        })
        .collect();
    link_records.sort_by(|left, right| left.0.cmp(&right.0));
    for (chunk_index, chunk) in link_records.chunks(LINK_CHUNK_SIZE).enumerate() {
        let raw = serde_json::to_vec(chunk)
            .map_err(|error| CoreError::Storage(format!("encode link chunk: {error}")))?;
        let raw_size = raw.len() as u64;
        let compressed = gzip_json(&raw)?;
        let first_seq = (chunk_index * LINK_CHUNK_SIZE) as u64;
        let count = chunk.len() as u64;
        let reference = push_manifest_chunk(
            &mut manifest,
            &mut pending_chunks,
            compressed,
            raw_size,
            count,
        );
        link_sections.push(json!({
            "index": reference.index,
            "digest": reference.digest,
            "count": count,
            "first_seq": first_seq,
            "raw_size": raw_size,
        }));
    }

    manifest.summaries = json!({
        "format": "runtime-normalized-v2",
        "project_id": project_id,
        "run_id": run_id,
        "config_digest": config_digest,
        "counts": {
            "spans": spans.len(),
            "links": links.len(),
            "metrics": metrics.len(),
            "metric_samples": metric_samples_total,
            "state_intervals": state_interval_total,
            "span_chunks": span_sections.len(),
            "link_chunks": link_sections.len(),
            "metric_chunks": metric_chunk_total,
        },
        "sections": {
            "spans": span_sections,
            "links": link_sections,
            "metrics": metric_sections,
        },
        "clock": {
            "kind": clock_kind,
            "unit": "ns",
            "origin_ns": origin_ns,
            "domains": domains_value,
        },
        "capture": capture,
        "diagnostics": {
            "causal": causal,
            "lossy": lossy,
            "loss_notes": loss_notes,
        },
    });
    let manifest_bytes = artifact::manifest_bytes(&manifest)?;
    let digest = hash::digest_bytes(&manifest_bytes);
    Ok(BuiltRuntimeManifest {
        manifest_bytes,
        digest,
        pending_chunks,
    })
}

#[derive(Clone)]
pub(super) struct ChunkMeta {
    pub digest: String,
    pub min_start: Option<u128>,
    pub max_end: Option<u128>,
}

pub(super) struct RuntimeManifestView {
    pub span_chunks: Vec<ChunkMeta>,
    pub link_chunks: Vec<ChunkMeta>,
    pub metric_chunks: HashMap<String, Vec<ChunkMeta>>,
}

fn parse_section_chunks(
    value: &Value,
    manifest: &ArtifactManifest,
    label: &str,
) -> Result<Vec<ChunkMeta>> {
    let mut chunks = Vec::new();
    let items = value
        .as_array()
        .ok_or_else(|| CoreError::Storage(format!("runtime manifest {label} section is missing")))?;
    for item in items {
        let index = item["index"]
            .as_u64()
            .ok_or_else(|| CoreError::Storage(format!("runtime manifest {label} chunk has no index")))?;
        let digest = item["digest"]
            .as_str()
            .ok_or_else(|| CoreError::Storage(format!("runtime manifest {label} chunk has no digest")))?;
        match manifest.chunks.get(index as usize) {
            Some(reference) if reference.digest == digest => {}
            _ => {
                return Err(CoreError::Storage(format!(
                    "runtime manifest {label} chunk {index} does not match the manifest chunk list"
                )))
            }
        }
        chunks.push(ChunkMeta {
            digest: digest.to_string(),
            min_start: item["min_start_ns"]
                .as_str()
                .and_then(|value| value.parse::<u128>().ok()),
            max_end: item["max_end_ns"]
                .as_str()
                .and_then(|value| value.parse::<u128>().ok()),
        });
    }
    Ok(chunks)
}

pub(super) fn load_runtime_manifest(store: &Store, digest: &str) -> Result<RuntimeManifestView> {
    let manifest = store
        .read_manifest_blob(digest)?
        .ok_or_else(|| CoreError::Storage(format!("runtime manifest {digest} is missing")))?;
    if manifest.kind != RUNTIME_MANIFEST_KIND {
        return Err(CoreError::Storage(format!(
            "runtime artifact {digest} is a {} manifest, not {RUNTIME_MANIFEST_KIND}",
            manifest.kind
        )));
    }
    let sections = &manifest.summaries["sections"];
    let span_chunks = parse_section_chunks(&sections["spans"], &manifest, "spans")?;
    let link_chunks = parse_section_chunks(&sections["links"], &manifest, "links")?;
    let mut metric_chunks = HashMap::new();
    let metrics = sections["metrics"]
        .as_array()
        .ok_or_else(|| CoreError::Storage("runtime manifest metrics section is missing".into()))?;
    for item in metrics {
        let metric_id = item["metric_id"]
            .as_str()
            .ok_or_else(|| CoreError::Storage("runtime manifest metric has no metric_id".into()))?;
        let chunks = parse_section_chunks(&item["chunks"], &manifest, "metric chunks")?;
        metric_chunks.insert(metric_id.to_string(), chunks);
    }
    Ok(RuntimeManifestView {
        span_chunks,
        link_chunks,
        metric_chunks,
    })
}
