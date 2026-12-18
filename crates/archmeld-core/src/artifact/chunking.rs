// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Content-defined chunking for NDJSON export proofs.
//!
//! Boundaries only ever fall on line boundaries and are chosen from a hash of
//! the line itself, so unchanged regions keep identical chunks across exports
//! even when lines are inserted or removed elsewhere. The manifest records
//! byte offsets and lengths, so concatenating the chunks reproduces the exact
//! original bytes (including a missing final newline).

/// Minimum chunk size before a content-defined boundary is considered.
pub const EXPORT_CHUNK_MIN_BYTES: usize = 4 * 1024;
/// Maximum chunk size before a boundary is forced (except one oversized line).
pub const EXPORT_CHUNK_MAX_BYTES: usize = 128 * 1024;
const BOUNDARY_MASK: u64 = 0x7f;

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Byte ranges `(start, end)` of content-defined NDJSON chunks.
pub fn ndjson_chunk_ranges(raw: &[u8]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    if raw.is_empty() {
        return ranges;
    }
    let mut start = 0usize;
    let mut pos = 0usize;
    while pos < raw.len() {
        let line_end = raw[pos..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|offset| pos + offset + 1)
            .unwrap_or(raw.len());
        let chunk_len = line_end - start;
        let boundary = chunk_len >= EXPORT_CHUNK_MAX_BYTES
            || (chunk_len >= EXPORT_CHUNK_MIN_BYTES
                && (fnv1a64(&raw[pos..line_end]) & BOUNDARY_MASK) == 0);
        if boundary {
            ranges.push((start, line_end));
            start = line_end;
        }
        pos = line_end;
    }
    if start < raw.len() {
        ranges.push((start, raw.len()));
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(lines: usize) -> Vec<u8> {
        let mut raw = String::new();
        for index in 0..lines {
            raw.push_str(&format!(
                "{{\"type\":\"node\",\"id\":{index},\"name\":\"symbol_{index:05}\",\"path\":\"src/module_{}/file.py\"}}\n",
                index / 10
            ));
        }
        raw.into_bytes()
    }

    #[test]
    fn ranges_cover_exact_bytes_and_are_content_defined() {
        let raw = fixture(1200);
        let ranges = ndjson_chunk_ranges(&raw);
        assert!(ranges.len() > 2, "fixture must produce multiple chunks");
        assert_eq!(ranges.first().unwrap().0, 0);
        assert_eq!(ranges.last().unwrap().1, raw.len());
        for pair in ranges.windows(2) {
            assert_eq!(pair[0].1, pair[1].0);
        }
        let rebuilt: Vec<u8> = ranges
            .iter()
            .flat_map(|(start, end)| raw[*start..*end].to_vec())
            .collect();
        assert_eq!(rebuilt, raw);

        // Insert a line in the middle: chunks away from the insertion keep
        // their content (and therefore their CAS digest).
        let mut inserted = String::new();
        let mut lines: Vec<&str> = std::str::from_utf8(&raw).unwrap().lines().collect();
        lines.insert(600, "{\"type\":\"node\",\"id\":999999,\"name\":\"inserted\",\"path\":\"src/x.py\"}");
        for line in lines {
            inserted.push_str(line);
            inserted.push('\n');
        }
        let ranges2 = ndjson_chunk_ranges(inserted.as_bytes());
        let first: std::collections::BTreeSet<Vec<u8>> = ranges
            .iter()
            .map(|(start, end)| raw[*start..*end].to_vec())
            .collect();
        let second: std::collections::BTreeSet<Vec<u8>> = ranges2
            .iter()
            .map(|(start, end)| inserted.as_bytes()[*start..*end].to_vec())
            .collect();
        let shared = first.intersection(&second).count();
        assert!(
            shared >= 2,
            "content-defined boundaries must preserve chunks: {shared} shared"
        );
    }

    #[test]
    fn ranges_preserve_empty_and_missing_final_newline() {
        assert!(ndjson_chunk_ranges(b"").is_empty());
        let raw = b"{\"a\":1}\n{\"b\":2}";
        let ranges = ndjson_chunk_ranges(raw);
        assert_eq!(ranges, vec![(0, raw.len())]);
    }
}
