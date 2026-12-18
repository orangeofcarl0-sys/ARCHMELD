// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Runtime timeline and summary projections.

use super::*;
use super::manifest::{load_runtime_manifest, ChunkMeta, RUNTIME_MANIFEST_FORMAT};
use std::io::Read;

pub fn timeline(
    store: &Store,
    project_id: &str,
    run_id: &str,
    from_ns: Option<&str>,
    to_ns: Option<&str>,
    limit: usize,
) -> Result<Value> {
    validate::require_id("project_id", project_id)?;
    if limit == 0 || limit > MAX_TIMELINE {
        return Err(CoreError::invalid(format!("limit must be 1..={MAX_TIMELINE}")));
    }
    if let Some(value) = from_ns {
        require_decimal("from_ns", value)?;
    }
    if let Some(value) = to_ns {
        require_decimal("to_ns", value)?;
    }
    let from = from_ns.map(str::to_string);
    let to = to_ns.map(str::to_string);
    let run = store
        .conn
        .query_row(
            "SELECT snapshot_id, bound, lossy, loss_notes_json, clock_kind, clock_unit, clock_origin_ns,
                    capture_tool, capture_version, artifact_digest, span_count, clock_domains_json,
                    causal_json, metric_count, scenario_run_id, artifact_format
             FROM runtime_runs WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, i64>(1)? == 1,
                    row.get::<_, i64>(2)? == 1,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, String>(11)?,
                    row.get::<_, String>(12)?,
                    row.get::<_, i64>(13)?,
                    row.get::<_, Option<String>>(14)?,
                    row.get::<_, String>(15)?,
                ))
            },
        )
        .ok();
    let Some((
        snapshot,
        bound,
        lossy,
        notes,
        clock_kind,
        unit,
        origin,
        tool,
        version,
        artifact,
        total,
        domains_json,
        causal_json,
        metric_count,
        scenario_run,
        artifact_format,
    )) = run
    else {
        return Err(CoreError::not_found(format!("runtime run {run_id} not found")));
    };
    let domains: Vec<Value> = serde_json::from_str(&domains_json).unwrap_or_else(|_| vec![]);
    let causal: Value = serde_json::from_str(&causal_json).unwrap_or_else(|_| json!({}));
    let manifest_view = if artifact_format == RUNTIME_MANIFEST_FORMAT {
        let digest = artifact.as_deref().ok_or_else(|| {
            CoreError::Storage(format!("runtime run {run_id} has no manifest digest"))
        })?;
        Some(load_runtime_manifest(store, digest)?)
    } else {
        None
    };
    let total_order = domains.len() <= 1;
    let from_value = from.and_then(|value| value.parse::<u128>().ok());
    let to_value = to.and_then(|value| value.parse::<u128>().ok());
    let mut spans: Vec<SpanTuple> = Vec::new();
    let mut span_clocks: HashMap<String, String> = HashMap::new();
    if let Some(view) = &manifest_view {
        for chunk in &view.span_chunks {
            if chunk_outside_window(chunk, from_value, to_value) {
                continue;
            }
            let value = store.read_chunk_json_cached(&chunk.digest, "span chunk")?;
            let packed: Vec<SpanFields> = serde_json::from_value(value.as_ref().clone())
                .map_err(|error| CoreError::Storage(format!("span chunk json: {error}")))?;
            for fields in packed {
                ingest_span(&mut spans, &mut span_clocks, from_value, to_value, fields)?;
            }
        }
    } else {
        for payload in store.runtime_span_chunk_payloads(project_id, run_id)? {
            let packed: Vec<SpanFields> = decode_chunk_json(&payload, "span chunk")?;
            for fields in packed {
                ingest_span(&mut spans, &mut span_clocks, from_value, to_value, fields)?;
            }
        }
    }
    let mut statement = store.conn.prepare(
        "SELECT span_id,parent_id,name,kind,start_ns,end_ns,process_id,thread_id,attributes_json,clock_id
         FROM runtime_spans WHERE project_id=?1 AND run_id=?2",
    )?;
    let rows = statement.query_map((project_id, run_id), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, String>(9)?,
        ))
    })?;
    for row in rows {
        ingest_span(&mut spans, &mut span_clocks, from_value, to_value, row?)?;
    }
    if total_order {
        spans.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    } else {
        // Separate clock domains are never interleaved by bare numbers: two
        // machine clocks with different origins cannot be totally ordered
        // without calibration evidence.
        spans.sort_by(|a, b| (a.11.as_str(), a.0, a.1, &a.2).cmp(&(b.11.as_str(), b.0, b.1, &b.2)));
    }
    let truncated = spans.len() > limit;
    spans.truncate(limit);
    let observed = spans.len();
    let spans: Vec<Value> = spans
        .into_iter()
        .map(
            |(
                _,
                _,
                span_id,
                parent,
                name,
                kind,
                start,
                end,
                process,
                thread,
                attributes,
                clock_id,
            )| {
                json!({
                    "span_id": span_id,
                    "parent_span_id": parent,
                    "name": name,
                    "kind": kind,
                    "start_ns": start,
                    "end_ns": end,
                    "clock_id": clock_id,
                    "process_id": process,
                    "thread_id": thread,
                    "attributes": serde_json::from_str::<Value>(&attributes).unwrap_or_else(|_| json!({})),
                })
            },
        )
        .collect();

    let mut link_records: Vec<LinkFields> = Vec::new();
    if let Some(view) = &manifest_view {
        for chunk in &view.link_chunks {
            let value = store.read_chunk_json_cached(&chunk.digest, "link chunk")?;
            let packed: Vec<LinkFields> = serde_json::from_value(value.as_ref().clone())
                .map_err(|error| CoreError::Storage(format!("link chunk json: {error}")))?;
            link_records.extend(packed);
        }
    } else {
        for payload in store.runtime_link_chunk_payloads(project_id, run_id)? {
            link_records.extend(decode_chunk_json::<Vec<LinkFields>>(&payload, "link chunk")?);
        }
    }
    let mut link_statement = store.conn.prepare(
        "SELECT link_id,source_span_id,target_span_id,kind,correlation_id,cross_clock,attributes_json
         FROM runtime_links WHERE project_id=?1 AND run_id=?2 ORDER BY link_id",
    )?;
    let link_rows = link_statement.query_map((project_id, run_id), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, i64>(5)? == 1,
            row.get::<_, String>(6)?,
        ))
    })?;
    for row in link_rows {
        link_records.push(row?);
    }
    drop(link_statement);
    link_records.sort_by(|left, right| left.0.cmp(&right.0));
    let domain_lookup: HashMap<String, Value> = domains
        .iter()
        .filter_map(|domain| {
            domain
                .get("clock_id")
                .and_then(Value::as_str)
                .map(|id| (id.to_string(), domain.clone()))
        })
        .collect();
    let mut links = Vec::new();
    for (link_id, source, target, kind, correlation, cross_clock, attributes) in link_records {
        let (Some(source_clock), Some(target_clock)) = (
            span_clocks.get(&source).cloned(),
            span_clocks.get(&target).cloned(),
        ) else {
            // A dangling link was already rejected at import; keep the
            // timeline conservative if an older/corrupt ledger has one.
            continue;
        };
        let uncertainty = clock_uncertainty(&domain_lookup, &source_clock, &target_clock);
        links.push(json!({
            "link_id": link_id,
            "source_span_id": source,
            "target_span_id": target,
            "kind": kind,
            "correlation_id": correlation,
            "cross_clock": cross_clock,
            "source_clock_id": source_clock,
            "target_clock_id": target_clock,
            "clock_uncertainty_ns": uncertainty,
            "strength": link_strength(&kind),
            "attributes": serde_json::from_str::<Value>(&attributes).unwrap_or_else(|_| json!({})),
        }));
    }
    let links_truncated = links.len() > MAX_TIMELINE;
    links.truncate(MAX_TIMELINE);

    let metric_chunk_map = manifest_view
        .as_ref()
        .map(|view| &view.metric_chunks);
    let (counters, states, metrics_truncated) = load_timeline_metrics(
        store,
        project_id,
        run_id,
        from_value,
        to_value,
        limit,
        metric_chunk_map,
    )?;
    let observed_metrics = counters.len().saturating_add(states.len());

    let notes: Value = serde_json::from_str(&notes).unwrap_or_else(|_| json!([]));
    Ok(json!({
        "run_id": run_id,
        "snapshot_id": snapshot,
        "scenario_run_id": scenario_run,
        "bound": bound,
        "lossy": lossy,
        "loss_notes": notes,
        "clock": {
            "kind": clock_kind,
            "unit": unit,
            "origin_ns": origin,
            "domains": domains,
            "total_order": total_order,
            "ordering": if total_order {
                "single-clock-start-time"
            } else {
                "declared-clock-domain-then-local-time; no cross-domain total order"
            },
        },
        "capture": {"tool": tool, "version": version},
        "artifact_digest": artifact,
        "span_count": total,
        "spans": spans,
        "links": links,
        "links_truncated": links_truncated,
        "metric_count": metric_count,
        "counters": counters,
        "states": states,
        "metrics_truncated": metrics_truncated,
        "causal": causal,
        "truncated": truncated,
        "coverage": {
            "state": if truncated || metrics_truncated { "partial" } else { "complete" },
            "scope": "runtime run spans, counters and state intervals in the requested window",
            "expected_count": total as u64 + metric_count as u64,
            "observed_count": observed as u64 + observed_metrics as u64,
            "omitted_count": 0,
            "unresolved_count": 0,
            "limitations": if lossy { vec!["source export is lossy; see loss_notes"] } else { vec![] }
        }
    }))
}

/// Aggregate counts for a run without materializing the timeline. Used by
/// resource-budget tests and review surfaces that only need sizes.
pub fn runtime_summary(store: &Store, project_id: &str, run_id: &str) -> Result<Value> {
    validate::require_id("project_id", project_id)?;
    validate::require_id("run_id", run_id)?;
    let run = store
        .conn
        .query_row(
            "SELECT span_count, metric_count, artifact_digest, bound, lossy, capture_tool,
                    capture_version, scenario_run_id, artifact_raw_size, artifact_format
             FROM runtime_runs WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, i64>(3)? == 1,
                    row.get::<_, i64>(4)? == 1,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, String>(9)?,
                ))
            },
        )
        .ok();
    let Some((
        span_count,
        metric_count,
        artifact,
        bound,
        lossy,
        tool,
        version,
        scenario_run,
        artifact_raw_size,
        artifact_format,
    )) = run
    else {
        return Err(CoreError::not_found(format!("runtime run {run_id} not found")));
    };
    let manifest = if artifact_format == RUNTIME_MANIFEST_FORMAT {
        let digest = artifact.as_deref().ok_or_else(|| {
            CoreError::Storage(format!("runtime run {run_id} has no manifest digest"))
        })?;
        Some(store.read_manifest_blob(digest)?.ok_or_else(|| {
            CoreError::Storage(format!("runtime manifest {digest} is missing"))
        })?)
    } else {
        None
    };
    let (sample_count, interval_count) = if let Some(manifest) = &manifest {
        let counts = &manifest.summaries["counts"];
        (
            counts["metric_samples"].as_i64().unwrap_or(0),
            counts["state_intervals"].as_i64().unwrap_or(0),
        )
    } else {
        store.runtime_sample_counts(project_id, run_id)?
    };
    let counter_count: i64 = store.conn.query_row(
        "SELECT COUNT(*) FROM runtime_metrics
         WHERE project_id=?1 AND run_id=?2 AND kind='counter'",
        (project_id, run_id),
        |row| row.get(0),
    )?;
    let state_count: i64 = store.conn.query_row(
        "SELECT COUNT(*) FROM runtime_metrics
         WHERE project_id=?1 AND run_id=?2 AND kind='state'",
        (project_id, run_id),
        |row| row.get(0),
    )?;
    let stored_size = match (&artifact, &manifest) {
        (Some(digest), Some(manifest)) => {
            let mut total = store.blob_size(digest)?.unwrap_or(0);
            for chunk in &manifest.chunks {
                total = total.saturating_add(store.blob_size(&chunk.digest)?.unwrap_or(0));
            }
            Some(total)
        }
        (Some(digest), None) => store.blob_size(digest)?,
        (None, _) => None,
    };
    let artifact_size = if artifact_raw_size > 0 {
        Some(artifact_raw_size as u64)
    } else if let Some(manifest) = &manifest {
        Some(manifest.total_bytes)
    } else {
        // Legacy rows stored the uncompressed JSON; the blob size is raw.
        stored_size
    };
    Ok(json!({
        "run_id": run_id,
        "span_count": span_count,
        "metric_count": metric_count,
        "counter_count": counter_count,
        "state_count": state_count,
        "sample_count": sample_count,
        "state_interval_count": interval_count,
        "event_count": span_count as i64 + sample_count,
        "artifact_digest": artifact,
        "artifact_size": artifact_size,
        "artifact_stored_size": stored_size,
        "bound": bound,
        "lossy": lossy,
        "capture": {"tool": tool, "version": version},
        "scenario_run_id": scenario_run,
    }))
}

/// Load counters and states for a timeline window. Each series is capped at
/// `MAX_METRIC_SAMPLES_TIMELINE` samples and the number of series at `limit`;
/// both truncations are explicit instead of silently dropping data.
fn load_timeline_metrics(
    store: &Store,
    project_id: &str,
    run_id: &str,
    from_value: Option<u128>,
    to_value: Option<u128>,
    limit: usize,
    metric_chunk_map: Option<&HashMap<String, Vec<ChunkMeta>>>,
) -> Result<(Vec<Value>, Vec<Value>, bool)> {
    let mut statement = store.conn.prepare(
        "SELECT metric_id,kind,name,unit,clock_id,entity_id,attributes_json
         FROM runtime_metrics WHERE project_id=?1 AND run_id=?2
         ORDER BY kind, metric_id",
    )?;
    let rows = statement.query_map((project_id, run_id), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    let mut counters = Vec::new();
    let mut states = Vec::new();
    let mut truncated = false;
    let mut sample_statement = store.conn.prepare(
        "SELECT start_ns,end_ns,value_json,process_id,thread_id
         FROM runtime_metric_samples
         WHERE project_id=?1 AND run_id=?2 AND metric_id=?3 ORDER BY seq",
    )?;
    let mut chunk_statement = store.conn.prepare(
        "SELECT payload FROM runtime_metric_chunks
         WHERE project_id=?1 AND run_id=?2 AND metric_id=?3 ORDER BY chunk_seq",
    )?;
    for row in rows {
        let (metric_id, kind, name, unit, clock_id, entity_id, attributes) = row?;
        if counters.len() + states.len() >= limit {
            truncated = true;
            break;
        }
        let mut samples = Vec::new();
        let mut series_truncated = false;
        if let Some(map) = metric_chunk_map {
            if let Some(chunks) = map.get(&metric_id) {
                'chunks: for chunk in chunks {
                    if chunk_outside_window(chunk, from_value, to_value) {
                        continue;
                    }
                    let value = store.read_chunk_json_cached(&chunk.digest, "metric chunk")?;
                    let packed: Vec<(
                        String,
                        Option<String>,
                        Value,
                        Option<String>,
                        Option<String>,
                    )> = serde_json::from_value(value.as_ref().clone()).map_err(|error| {
                        CoreError::Storage(format!("metric chunk json: {error}"))
                    })?;
                    for (start, end, value, process, thread) in packed {
                        if !ingest_metric_sample(
                            &mut samples,
                            &mut series_truncated,
                            &mut truncated,
                            &kind,
                            from_value,
                            to_value,
                            start,
                            end,
                            value,
                            process,
                            thread,
                        )? {
                            break 'chunks;
                        }
                    }
                }
            }
        } else {
            let mut chunk_rows = chunk_statement.query((project_id, run_id, &metric_id))?;
            'chunks: while let Some(row) = chunk_rows.next()? {
                let payload: Vec<u8> = row.get(0)?;
                let mut decoder = flate2::read::GzDecoder::new(payload.as_slice());
                let mut raw = Vec::new();
                decoder
                    .read_to_end(&mut raw)
                    .map_err(|error| CoreError::Storage(format!("decode metric chunk: {error}")))?;
                let packed: Vec<(String, Option<String>, Value, Option<String>, Option<String>)> =
                    serde_json::from_slice(&raw).map_err(|error| {
                        CoreError::Storage(format!("metric chunk json: {error}"))
                    })?;
                for (start, end, value, process, thread) in packed {
                    if !ingest_metric_sample(
                        &mut samples,
                        &mut series_truncated,
                        &mut truncated,
                        &kind,
                        from_value,
                        to_value,
                        start,
                        end,
                        value,
                        process,
                        thread,
                    )? {
                        break 'chunks;
                    }
                }
            }
        }
        if metric_chunk_map.is_none() && !series_truncated && samples.len() < MAX_METRIC_SAMPLES_TIMELINE {
            let sample_rows = sample_statement.query_map(
                (project_id, run_id, &metric_id),
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                },
            )?;
            for sample in sample_rows {
                let (start, end, value_json, process, thread) = sample?;
                let value = serde_json::from_str::<Value>(&value_json).unwrap_or(Value::Null);
                if !ingest_metric_sample(
                    &mut samples,
                    &mut series_truncated,
                    &mut truncated,
                    &kind,
                    from_value,
                    to_value,
                    start,
                    end,
                    value,
                    process,
                    thread,
                )? {
                    break;
                }
            }
        }
        let attributes: Value = serde_json::from_str(&attributes).unwrap_or_else(|_| json!({}));
        let sample_count = samples.len();
        if kind == "counter" {
            counters.push(json!({
                "counter_id": metric_id,
                "name": name,
                "unit": unit,
                "clock_id": clock_id,
                "entity_id": entity_id,
                "attributes": attributes,
                "samples": samples,
                "sample_count": sample_count,
                "samples_truncated": series_truncated,
            }));
        } else {
            states.push(json!({
                "state_id": metric_id,
                "name": name,
                "unit": unit,
                "clock_id": clock_id,
                "entity_id": entity_id,
                "attributes": attributes,
                "intervals": samples,
                "interval_count": sample_count,
                "intervals_truncated": series_truncated,
            }));
        }
    }
    Ok((counters, states, truncated))
}

fn chunk_outside_window(chunk: &ChunkMeta, from: Option<u128>, to: Option<u128>) -> bool {
    if let Some(from) = from {
        if matches!(chunk.max_end, Some(end) if end < from) {
            return true;
        }
    }
    if let Some(to) = to {
        if matches!(chunk.min_start, Some(start) if start > to) {
            return true;
        }
    }
    false
}

type SpanFields = (
    String,
    Option<String>,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
);

type SpanTuple = (
    u128,
    u128,
    String,
    Option<String>,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
);

type LinkFields = (
    String,
    String,
    String,
    String,
    Option<String>,
    bool,
    String,
);

fn decode_chunk_json<T: serde::de::DeserializeOwned>(payload: &[u8], label: &str) -> Result<T> {
    let mut decoder = flate2::read::GzDecoder::new(payload);
    let mut raw = Vec::new();
    decoder
        .read_to_end(&mut raw)
        .map_err(|error| CoreError::Storage(format!("decode {label}: {error}")))?;
    serde_json::from_slice(&raw).map_err(|error| CoreError::Storage(format!("{label} json: {error}")))
}

fn ingest_span(
    spans: &mut Vec<SpanTuple>,
    clocks: &mut HashMap<String, String>,
    from_value: Option<u128>,
    to_value: Option<u128>,
    fields: SpanFields,
) -> Result<()> {
    let (span_id, parent, name, kind, start, end, process, thread, attributes, clock_id) = fields;
    let start_value = start
        .parse::<u128>()
        .map_err(|_| CoreError::Storage("bad start_ns".into()))?;
    let end_value = end
        .parse::<u128>()
        .map_err(|_| CoreError::Storage("bad end_ns".into()))?;
    // Keep every span's clock for link resolution even when the time window
    // filters the span out of the returned list.
    clocks.insert(span_id.clone(), clock_id.clone());
    if let Some(from_value) = from_value {
        if end_value < from_value {
            return Ok(());
        }
    }
    if let Some(to_value) = to_value {
        if start_value > to_value {
            return Ok(());
        }
    }
    spans.push((
        start_value,
        end_value,
        span_id,
        parent,
        name,
        kind,
        start,
        end,
        process,
        thread,
        attributes,
        clock_id,
    ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ingest_metric_sample(
    samples: &mut Vec<Value>,
    series_truncated: &mut bool,
    truncated: &mut bool,
    kind: &str,
    from_value: Option<u128>,
    to_value: Option<u128>,
    start: String,
    end: Option<String>,
    value: Value,
    process: Option<String>,
    thread: Option<String>,
) -> Result<bool> {
    let start_value = start
        .parse::<u128>()
        .map_err(|_| CoreError::Storage("bad metric start_ns".into()))?;
    let end_value = match &end {
        Some(end) => end
            .parse::<u128>()
            .map_err(|_| CoreError::Storage("bad metric end_ns".into()))?,
        None => start_value,
    };
    if let Some(from_value) = from_value {
        if end_value < from_value {
            return Ok(true);
        }
    }
    if let Some(to_value) = to_value {
        if start_value > to_value {
            return Ok(true);
        }
    }
    if samples.len() >= MAX_METRIC_SAMPLES_TIMELINE {
        *series_truncated = true;
        *truncated = true;
        return Ok(false);
    }
    if kind == "counter" {
        samples.push(json!({
            "timestamp_ns": start,
            "value": value,
            "process_id": process,
            "thread_id": thread,
        }));
    } else {
        samples.push(json!({
            "start_ns": start,
            "end_ns": end,
            "value": value,
            "process_id": process,
            "thread_id": thread,
        }));
    }
    Ok(true)
}
