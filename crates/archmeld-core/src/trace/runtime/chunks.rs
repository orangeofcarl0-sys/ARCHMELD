// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Gzip-compressed chunk encoders for large runtime trace sections.

use super::*;
use std::io::Write;

pub(super) fn gzip_json(raw: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(raw)
        .map_err(|error| CoreError::Storage(format!("compress chunk: {error}")))?;
    encoder
        .finish()
        .map_err(|error| CoreError::Storage(format!("compress chunk: {error}")))
}

/// Pack one metric chunk as a gzip-compressed JSON array of
/// `[start_ns, end_ns, value, process_id, thread_id]` tuples. Returns the
/// compressed bytes and the uncompressed JSON length for the manifest.
pub(super) fn encode_metric_chunk(samples: &[RawMetricSample]) -> Result<(Vec<u8>, u64)> {
    let packed: Vec<(&str, Option<&str>, &Value, Option<&str>, Option<&str>)> = samples
        .iter()
        .map(|sample| {
            (
                sample.start_ns.as_str(),
                sample.end_ns.as_deref(),
                &sample.value,
                sample.process_id.as_deref(),
                sample.thread_id.as_deref(),
            )
        })
        .collect();
    let raw = serde_json::to_vec(&packed)
        .map_err(|error| CoreError::Storage(format!("encode metric chunk: {error}")))?;
    let raw_size = raw.len() as u64;
    Ok((gzip_json(&raw)?, raw_size))
}

/// Pack one span chunk as a gzip-compressed JSON array of span tuples.
/// Returns the compressed bytes and the uncompressed JSON length.
pub(super) fn encode_span_chunk(spans: &[&RawSpan]) -> Result<(Vec<u8>, u64)> {
    let attributes: Vec<String> = spans
        .iter()
        .map(|span| serde_json::to_string(&span.attributes).unwrap_or_else(|_| "{}".to_string()))
        .collect();
    let packed: Vec<(
        &str,
        Option<&str>,
        &str,
        &str,
        &str,
        &str,
        Option<&str>,
        Option<&str>,
        &str,
        &str,
    )> = spans
        .iter()
        .zip(attributes.iter())
        .map(|(span, attributes)| {
            (
                span.span_id.as_str(),
                span.parent_id.as_deref(),
                span.name.as_str(),
                span.kind.as_str(),
                span.start_ns.as_str(),
                span.end_ns.as_str(),
                span.process_id.as_deref(),
                span.thread_id.as_deref(),
                attributes.as_str(),
                span.clock_id.as_str(),
            )
        })
        .collect();
    let raw = serde_json::to_vec(&packed)
        .map_err(|error| CoreError::Storage(format!("encode span chunk: {error}")))?;
    let raw_size = raw.len() as u64;
    Ok((gzip_json(&raw)?, raw_size))
}
