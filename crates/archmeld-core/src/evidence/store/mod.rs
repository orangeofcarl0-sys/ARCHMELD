// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Evidence ledger: SQLite facts + content-addressed object store.
//!
//! One `Store` owns one writable connection (single writer). SQLite is the
//! authority for snapshots, evidence, entities, relations and run state; the
//! object store holds raw bytes addressed by SHA-256.

mod artifacts;
mod execution;
pub(crate) use artifacts::put_blob_in_tx;
pub use execution::{ActiveGrantRun, VerificationRunStart};
pub(crate) mod graph;
mod graph_reader;
mod graph_write;
mod import;
pub(crate) mod payload;
mod policy;
mod snapshot_manifest;
mod types;
pub(crate) mod validate;
mod working_copy;
pub use working_copy::{default_retained_expiry, WorkingCopySpec};

pub use import::{FaultPoint, ImportOutcome, ImportStatus, PublishedCounts};
pub use types::*;

use crate::error::{CoreError, Result};
use crate::hash;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCHEMA_VERSION: i64 = 30;

const TERMINAL_JOB_STATES: &str = "'succeeded','failed','cancelled','timed_out','blocked'";

/// A persisted review report is a bounded evidence object. Larger outputs must
/// be reviewed with `detail=full` instead of being silently stored in SQLite.
const MAX_REVIEW_REPORT_BYTES: usize = 8 * 1024 * 1024;

/// Pin id used by `freeze_review_candidate` for one CAS object.
pub(crate) fn freeze_pin_id(digest: &str) -> String {
    format!(
        "freeze.{}",
        digest
            .strip_prefix("sha256:")
            .unwrap_or(digest)
            .chars()
            .take(32)
            .collect::<String>()
    )
}

/// Recursively collect `blob_digest` values from a persisted review report.
/// The traversal is deliberately narrow: only that key is treated as a CAS
/// reference, so ordinary content digests are not pinned by accident.
fn collect_blob_digests(value: &Value, set: &mut std::collections::BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                if key == "blob_digest" {
                    if let Some(digest) = item.as_str() {
                        if digest.starts_with("sha256:") {
                            set.insert(digest.to_string());
                        }
                    }
                } else {
                    collect_blob_digests(item, set);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_blob_digests(item, set);
            }
        }
        _ => {}
    }
}
/// Stable identity for a persisted review report. Timings and the absolute
/// workspace path are excluded so retries of the same state reuse one report
/// and one pin set; base/candidate/mode are part of the identity so the same
/// output cannot be replayed under different provenance columns.
fn review_report_identity(
    base_snapshot_id: &str,
    candidate_snapshot_id: Option<&str>,
    mode: &str,
    output: &Value,
) -> Result<(String, String)> {
    let mut stable_output = output.clone();
    if let Some(object) = stable_output.as_object_mut() {
        object.remove("timings");
        object.remove("workspace");
    }
    let identity = serde_json::json!({
        "base_snapshot_id": base_snapshot_id,
        "candidate_snapshot_id": candidate_snapshot_id,
        "mode": mode,
        "output": stable_output,
    });
    let identity_digest = hash::digest_value(&identity)
        .map_err(|err| CoreError::Storage(format!("review report identity: {err}")))?;
    let report_id = format!(
        "review.{}",
        identity_digest
            .strip_prefix("sha256:")
            .unwrap_or(&identity_digest)
            .chars()
            .take(32)
            .collect::<String>()
    );
    Ok((identity_digest, report_id))
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) struct BlobInfo {
    pub size: u64,
    pub is_utf8: bool,
    pub path: PathBuf,
}

/// Description used to register a snapshot before analysis batches arrive.
#[derive(Debug, Clone)]
pub struct SnapshotInsert {
    pub snapshot_id: String,
    pub project_id: String,
    pub config_digest: String,
    pub environment_digest: String,
    pub exclusions_digest: String,
    pub manifest_artifact: String,
    pub stable: bool,
    pub coverage: Coverage,
    pub payload: serde_json::Value,
    pub files: Vec<FileEntry>,
}

/// Project-scoped tables whose rows carry `(id, revision, payload_json)`.
/// Using an enum keeps table and id-column names out of call sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionTable {
    Claims,
    Architectures,
    Plans,
    Changesets,
    BehaviorContracts,
}

impl RevisionTable {
    pub fn table(self) -> &'static str {
        match self {
            Self::Claims => "claims",
            Self::Architectures => "architectures",
            Self::Plans => "plans",
            Self::Changesets => "changesets",
            Self::BehaviorContracts => "behavior_contracts",
        }
    }

    pub fn id_column(self) -> &'static str {
        match self {
            Self::Claims => "claim_id",
            Self::Architectures => "architecture_id",
            Self::Plans => "plan_id",
            Self::Changesets => "changeset_id",
            Self::BehaviorContracts => "contract_id",
        }
    }
}

pub struct Store {
    pub(crate) conn: Connection,
    root: PathBuf,
    objects: PathBuf,
    pub(crate) graph_cache: RefCell<HashMap<(String, String), Arc<graph::GraphSnapshot>>>,
    graph_readers: RefCell<HashMap<(String, String), Arc<graph_reader::GraphReader>>>,
    chunk_cache: Arc<Mutex<graph_reader::ChunkCache>>,
}

impl Drop for Store {
    fn drop(&mut self) {
        // Best effort: a clean CLI exit shrinks the WAL even when the caller
        // does not invoke `close()`.
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    }
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total += dir_size(&entry.path());
        } else if let Ok(metadata) = entry.metadata() {
            total += metadata.len();
        }
    }
    total
}

/// One stored execution grant, as returned by [`Store::execution_grant`].
#[derive(Debug, Clone)]
pub struct ExecutionGrantRow {
    pub project_id: String,
    pub grant_id: String,
    pub kind: String,
    pub workspace_handle: String,
    pub snapshot_id: Option<String>,
    pub issued_by: String,
    pub reason: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub expires_source: String,
    pub policy_exception: Option<String>,
    pub renewed_from: Option<String>,
}

fn grant_sql_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExecutionGrantRow> {
    Ok(ExecutionGrantRow {
        project_id: row.get(0)?,
        grant_id: row.get(1)?,
        kind: row.get(2)?,
        workspace_handle: row.get(3)?,
        snapshot_id: row.get(4)?,
        issued_by: row.get(5)?,
        reason: row.get(6)?,
        created_at: row.get(7)?,
        expires_at: row.get(8)?,
        revoked_at: row.get(9)?,
        expires_source: row.get(10)?,
        policy_exception: row.get(11)?,
        renewed_from: row.get(12)?,
    })
}

impl Store {
    /// Open (or create) a ledger under `root`. Creates `state.sqlite3` and the
    /// `objects/` CAS. Never deletes an existing database: migrations either
    /// apply forward or fail and roll back.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let objects = root.join("objects");
        fs::create_dir_all(objects.join("sha256"))?;
        fs::create_dir_all(objects.join("tmp"))?;
        let conn = Connection::open(root.join("state.sqlite3"))?;
        let mut store = Self {
            conn,
            root,
            objects,
            graph_cache: RefCell::new(HashMap::new()),
            graph_readers: RefCell::new(HashMap::new()),
            chunk_cache: Arc::new(Mutex::new(graph_reader::ChunkCache::new(
                graph_reader::DEFAULT_CHUNK_CACHE_BYTES,
            ))),
        };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    /// Ledger root. Verification sandboxes and other transient artifacts live
    /// under this directory, never inside the user workspace.
    pub fn state_root(&self) -> &Path {
        &self.root
    }

    /// In-memory SQLite for tests; the CAS still uses `root` on disk so blob
    /// verification runs against real bytes.
    pub fn open_in_memory(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let objects = root.join("objects");
        fs::create_dir_all(objects.join("sha256"))?;
        fs::create_dir_all(objects.join("tmp"))?;
        let conn = Connection::open_in_memory()?;
        let mut store = Self {
            conn,
            root,
            objects,
            graph_cache: RefCell::new(HashMap::new()),
            graph_readers: RefCell::new(HashMap::new()),
            chunk_cache: Arc::new(Mutex::new(graph_reader::ChunkCache::new(
                graph_reader::DEFAULT_CHUNK_CACHE_BYTES,
            ))),
        };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn configure(&mut self) -> Result<()> {
        // `auto_vacuum` only takes effect before the first table is created; it
        // is a no-op for existing databases until `VACUUM` runs.
        self.conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        self.conn.pragma_update(None, "synchronous", "FULL")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        self.conn
            .execute_batch("PRAGMA journal_size_limit=67108864; PRAGMA wal_autocheckpoint=1000;")?;
        self.conn.busy_timeout(Duration::from_secs(5))?;
        Ok(())
    }

    /// Checkpoint the WAL. `TRUNCATE` also shrinks the WAL file after a bulk
    /// import; `PASSIVE` is the cheap close/drop variant.
    pub fn checkpoint(&self, truncate: bool) -> Result<()> {
        let mode = if truncate { "TRUNCATE" } else { "PASSIVE" };
        self.conn
            .query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |row| {
                row.get::<_, i64>(0)
            })?;
        Ok(())
    }

    /// Reclaim free pages when incremental auto-vacuum is enabled.
    ///
    /// SQLite's `PRAGMA incremental_vacuum` releases one page per statement
    /// step on this engine; loop until the freelist is empty so bulk staging
    /// deletion does not leave a permanently half-empty database file. Legacy
    /// ledgers with `auto_vacuum=0` are left for an explicit `storage compact`.
    pub(crate) fn reclaim_free_pages(&self) -> Result<()> {
        let auto_vacuum: i64 = self
            .conn
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        if auto_vacuum != 2 {
            return Ok(());
        }
        let free: i64 = self
            .conn
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
        if free <= 0 {
            return Ok(());
        }
        // Each statement step releases one page; run them in one write
        // transaction so synchronous=FULL pays one fsync instead of one per
        // page (measured 35 s vs 0.1 s for 5,000 pages).
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let reclaimed: Result<()> = (|| {
            for _ in 0..free {
                self.conn.execute_batch("PRAGMA incremental_vacuum;")?;
            }
            Ok(())
        })();
        match reclaimed {
            Ok(()) => {
                if let Err(error) = self.conn.execute_batch("COMMIT") {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    return Err(error.into());
                }
                Ok(())
            }
            Err(error) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    pub fn artifact_kind_counts(&self) -> Result<Value> {
        let mut statement = self.conn.prepare(
            "SELECT COALESCE(artifact_kind, 'legacy'), COUNT(*), COALESCE(SUM(size_bytes),0)
             FROM artifacts GROUP BY COALESCE(artifact_kind, 'legacy') ORDER BY 1",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut result = serde_json::Map::new();
        for row in rows {
            let (kind, count, bytes) = row?;
            result.insert(kind, json!({"count": count, "bytes": bytes}));
        }
        Ok(Value::Object(result))
    }

    /// Storage facts for `storage status`: SQLite pages/files plus the CAS.
    pub fn storage_stats(&self) -> Result<Value> {
        let page_size: i64 = self
            .conn
            .query_row("PRAGMA page_size", [], |row| row.get(0))?;
        let page_count: i64 = self
            .conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))?;
        let freelist_count: i64 = self
            .conn
            .query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
        let auto_vacuum: i64 = self
            .conn
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        let journal_mode: String = self
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        let journal_size_limit: i64 = self
            .conn
            .query_row("PRAGMA journal_size_limit", [], |row| row.get(0))?;
        let wal_autocheckpoint: i64 = self
            .conn
            .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))?;
        let db = self.root.join("state.sqlite3");
        let wal = self.root.join("state.sqlite3-wal");
        let objects = self.objects.join("sha256");
        let object_bytes = dir_size(&objects);
        let object_tmp = self.objects.join("tmp");
        let tmp_bytes = dir_size(&object_tmp);
        let index_runs_bytes = dir_size(&self.root.join("index-runs"));
        let exports_bytes = dir_size(&self.root.join("exports"));
        let mut component_bytes = serde_json::Map::new();
        for (name, directory) in [
            ("state_db", self.root.clone()),
            ("objects", self.root.join("objects")),
            ("index_work", self.root.join("index-work")),
            ("index_work_tmp", self.root.join("index-work-tmp")),
            ("index_graph", self.root.join("index-graph")),
            ("codegraph", self.root.join("codegraph")),
            ("index_runs", self.root.join("index-runs")),
            ("exports", self.root.join("exports")),
            ("staging", self.root.join("staging")),
            ("verify_sandboxes", self.root.join("verify-sandboxes")),
            ("scenario_sandboxes", self.root.join("scenario-sandboxes")),
            ("backups", self.root.join("backups")),
            ("workspaces", self.root.join("workspaces")),
        ] {
            let bytes = if name == "state_db" {
                fs::metadata(&db).map(|meta| meta.len()).unwrap_or(0)
                    + fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0)
            } else {
                dir_size(&directory)
            };
            component_bytes.insert(name.to_string(), json!(bytes));
        }
        let mut unclassified_bytes = 0u64;
        let mut unclassified_paths = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if crate::artifact::is_known_state_entry(&name) {
                    continue;
                }
                if let Ok(metadata) = entry.metadata() {
                    let bytes = if metadata.is_dir() {
                        dir_size(&entry.path())
                    } else {
                        metadata.len()
                    };
                    unclassified_bytes += bytes;
                    unclassified_paths.push(json!({"path": name, "bytes": bytes}));
                }
            }
        }
        Ok(json!({
            "component_bytes": Value::Object(component_bytes),
            "unclassified_bytes": unclassified_bytes,
            "unclassified_paths": unclassified_paths,
            "state_root": self.root.to_string_lossy(),
            "page_size": page_size,
            "page_count": page_count,
            "freelist_count": freelist_count,
            "auto_vacuum": auto_vacuum,
            "journal_mode": journal_mode,
            "journal_size_limit": journal_size_limit,
            "wal_autocheckpoint": wal_autocheckpoint,
            "db_bytes": fs::metadata(&db).map(|meta| meta.len()).unwrap_or(0),
            "wal_bytes": fs::metadata(&wal).map(|meta| meta.len()).unwrap_or(0),
            "cas_bytes": object_bytes,
            "cas_tmp_bytes": tmp_bytes,
            "index_runs_bytes": index_runs_bytes,
            "exports_bytes": exports_bytes,
        }))
    }

    /// Checkpoint and drop the connection. Callers that need a hard error can
    /// use this instead of relying on `Drop`.
    pub fn close(self) -> Result<()> {
        self.checkpoint(true)?;
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(CoreError::Storage(format!(
                "database schema {version} is newer than this binary ({SCHEMA_VERSION}); refusing to downgrade"
            )));
        }
        if version < 1 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0001_init.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 1)?;
            tx.commit()?;
        }
        if version < 2 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0002_jobs_events.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 2)?;
            tx.commit()?;
        }
        if version < 3 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0003_event_retention.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 3)?;
            tx.commit()?;
        }
        if version < 4 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0004_project_lifecycle.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 4)?;
            tx.commit()?;
        }
        if version < 5 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0005_workspace_handles.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (5, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 5)?;
            tx.commit()?;
        }
        if version < 6 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0006_runtime.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (6, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 6)?;
            tx.commit()?;
        }
        if version < 7 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0007_scenarios.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (7, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 7)?;
            tx.commit()?;
        }
        if version < 8 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0008_runtime_causal.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (8, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 8)?;
            tx.commit()?;
        }
        if version < 9 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0009_interpretation.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (9, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 9)?;
            tx.commit()?;
        }
        if version < 10 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0010_plans.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (10, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 10)?;
            tx.commit()?;
        }
        if version < 11 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0011_changesets.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (11, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 11)?;
            tx.commit()?;
        }
        if version < 12 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0012_apply_journal.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (12, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 12)?;
            tx.commit()?;
        }
        if version < 13 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0013_verification.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (13, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 13)?;
            tx.commit()?;
        }
        if version < 14 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0014_instigator.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (14, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 14)?;
            tx.commit()?;
        }
        if version < 15 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0015_drift_backup.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (15, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 15)?;
            tx.commit()?;
        }
        if version < 16 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0016_retention.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (16, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 16)?;
            tx.commit()?;
        }
        if version < 17 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0017_runtime_metrics.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (17, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 17)?;
            tx.commit()?;
        }
        if version < 18 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0018_scenario_trace_link.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (18, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 18)?;
            tx.commit()?;
        }
        if version < 19 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0019_evidence_model.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (19, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 19)?;
            tx.commit()?;
        }
        if version < 20 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0020_review_reports.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (20, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 20)?;
            tx.commit()?;
        }
        if version < 21 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0021_authority.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (21, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 21)?;
            tx.commit()?;
        }
        if version < 22 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0022_storage_maintenance.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (22, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 22)?;
            tx.commit()?;
        }
        if version < 23 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0023_runtime_metric_chunks.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (23, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 23)?;
            tx.commit()?;
        }
        if version < 24 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0024_runtime_span_chunks.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (24, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 24)?;
            tx.commit()?;
        }
        if version < 25 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0025_runtime_artifact_raw_size.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (25, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 25)?;
            tx.commit()?;
        }
        if version < 26 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0026_compact_graph_indexes.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (26, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 26)?;
            tx.commit()?;
        }
        if version < 27 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0027_snapshot_graphs.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (27, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 27)?;
            tx.commit()?;
        }
        if version < 28 {
            // Rebuilding the graph child tables needs FK checks disabled for
            // the drop/rename; replacement triggers keep the check for legacy
            // snapshots, so re-enable immediately after the migration.
            self.conn.execute_batch("PRAGMA foreign_keys=OFF;")?;
            let migrated = (|| -> Result<()> {
                let tx = self.conn.transaction()?;
                tx.execute_batch(include_str!("migrations/0028_graph_overlay_fks.sql"))?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (28, ?1)",
                    (now_unix(),),
                )?;
                tx.pragma_update(None, "user_version", 28)?;
                tx.commit()?;
                Ok(())
            })();
            self.conn.execute_batch("PRAGMA foreign_keys=ON;")?;
            migrated?;
        }
        if version < 29 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!("migrations/0029_artifact_lifecycle.sql"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (29, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 29)?;
            tx.commit()?;
        }
        if version < 30 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(include_str!(
                "migrations/0030_grant_policy_and_cancellation.sql"
            ))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (30, ?1)",
                (now_unix(),),
            )?;
            tx.pragma_update(None, "user_version", 30)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Register a project. The mode is immutable; a conflicting re-registration
    /// is rejected instead of silently changing ownership semantics.
    pub fn ensure_project(&mut self, project_id: &str, mode: &str) -> Result<()> {
        validate::require_id("project_id", project_id)?;
        if !matches!(mode, "manager" | "expedition") {
            return Err(CoreError::invalid(format!(
                "project mode must be manager or expedition, got {mode}"
            )));
        }
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT mode FROM projects WHERE project_id=?1",
                (project_id,),
                |row| row.get(0),
            )
            .ok();
        match existing {
            Some(existing_mode) if existing_mode != mode => Err(CoreError::conflict(format!(
                "project {project_id} is already registered as {existing_mode}"
            ))),
            Some(_) => Ok(()),
            None => {
                self.conn.execute(
                    "INSERT INTO projects (project_id, mode, revision, state, created_at)
                     VALUES (?1, ?2, 0, 'open', ?3)",
                    (project_id, mode, now_unix()),
                )?;
                Ok(())
            }
        }
    }

    pub(crate) fn ensure_project_exists(&self, project_id: &str) -> Result<()> {
        let exists: Option<String> = self
            .conn
            .query_row(
                "SELECT project_id FROM projects WHERE project_id=?1",
                (project_id,),
                |row| row.get(0),
            )
            .ok();
        match exists {
            Some(_) => Ok(()),
            None => Err(CoreError::not_found(format!(
                "project {project_id} is not registered"
            ))),
        }
    }

    /// Register a snapshot manifest. Raw manifest bytes must already be in the
    /// CAS; the row stores their digest, never a copied blob.
    pub fn insert_snapshot(&mut self, insert: SnapshotInsert) -> Result<()> {
        validate::require_digest("snapshot_id", &insert.snapshot_id)?;
        validate::require_digest("config_digest", &insert.config_digest)?;
        validate::require_digest("environment_digest", &insert.environment_digest)?;
        validate::require_digest("exclusions_digest", &insert.exclusions_digest)?;
        validate::require_digest("manifest_artifact", &insert.manifest_artifact)?;
        if self.blob_info(&insert.manifest_artifact)?.is_none() {
            return Err(CoreError::invalid(format!(
                "snapshot manifest {} is not in the object store",
                insert.manifest_artifact
            )));
        }
        let project_mode: Option<String> = self
            .conn
            .query_row(
                "SELECT mode FROM projects WHERE project_id=?1",
                (&insert.project_id,),
                |row| row.get(0),
            )
            .ok();
        if project_mode.is_none() {
            return Err(CoreError::not_found(format!(
                "project {} is not registered",
                insert.project_id
            )));
        }
        let payload_json = hash::canonical_json(&insert.payload)
            .map_err(|err| CoreError::invalid(format!("snapshot payload: {err}")))?;
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT payload_json FROM snapshots WHERE snapshot_id=?1",
                (&insert.snapshot_id,),
                |row| row.get(0),
            )
            .ok();
        if let Some(existing) = existing {
            let existing_value: serde_json::Value = serde_json::from_str(&existing)
                .map_err(|err| CoreError::Storage(format!("stored snapshot payload is corrupt: {err}")))?;
            if snapshot_identity(&existing_value)? == snapshot_identity(&insert.payload)? {
                return Ok(());
            }
            return Err(CoreError::conflict(format!(
                "snapshot {} already exists with a different content identity",
                insert.snapshot_id
            )));
        }
        let mut seen_paths = std::collections::HashSet::new();
        for file in &insert.files {
            validate::validate_path("snapshot.files[].path", &file.path)?;
            validate::require_digest("snapshot.files[].blob_digest", &file.blob_digest)?;
            if !seen_paths.insert(file.path.clone()) {
                return Err(CoreError::invalid(format!(
                    "snapshot manifest has a duplicate path: {}",
                    file.path
                )));
            }
            if self.blob_info(&file.blob_digest)?.is_none() {
                return Err(CoreError::invalid(format!(
                    "snapshot file {} references blob {} that is not in the object store",
                    file.path, file.blob_digest
                )));
            }
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO snapshots
             (snapshot_id, project_id, config_digest, environment_digest, exclusions_digest,
              manifest_artifact, stable, coverage_json, payload_json, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            (
                &insert.snapshot_id,
                &insert.project_id,
                &insert.config_digest,
                &insert.environment_digest,
                &insert.exclusions_digest,
                &insert.manifest_artifact,
                if insert.stable { 1 } else { 0 },
                serde_json::to_string(&insert.coverage).expect("coverage serializes"),
                payload_json,
                now_unix(),
            ),
        )?;
        for file in &insert.files {
            tx.execute(
                "INSERT INTO files
                 (project_id, snapshot_id, path, blob_digest, size_bytes, role, origin, executable, git_blob)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                (
                    &insert.project_id,
                    &insert.snapshot_id,
                    &file.path,
                    &file.blob_digest,
                    file.size_bytes as i64,
                    file.role.as_str(),
                    file.origin.as_str(),
                    if file.executable { 1 } else { 0 },
                    file.git_blob.as_deref(),
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Store raw bytes and return `sha256:<hex>`. The blob is written and
    /// fsynced before the artifact row becomes visible; a crash can only leave
    /// an unreferenced object, never a dangling reference.
    pub fn put_blob(&mut self, bytes: &[u8], media_type: &str) -> Result<String> {
        self.put_blob_kind(bytes, media_type, None)
    }

    /// Store bytes and record their artifact class in the same metadata row.
    pub fn put_blob_kind(
        &mut self,
        bytes: &[u8],
        media_type: &str,
        artifact_kind: Option<&str>,
    ) -> Result<String> {
        if media_type.is_empty() {
            return Err(CoreError::invalid("media_type must not be empty"));
        }
        let digest = hash::digest_bytes(bytes);
        let size = bytes.len() as u64;
        let existing: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT size_bytes, media_type FROM artifacts WHERE digest=?1",
                (&digest,),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        if let Some((existing_size, _)) = existing {
            if existing_size as u64 != size {
                return Err(CoreError::Storage(format!(
                    "artifact {digest} is indexed with size {existing_size} but new bytes have size {size}"
                )));
            }
            if let Some(kind) = artifact_kind {
                self.conn.execute(
                    "UPDATE artifacts SET artifact_kind=COALESCE(artifact_kind, ?2) WHERE digest=?1",
                    (&digest, kind),
                )?;
            }
            return Ok(digest);
        }
        let is_utf8 = std::str::from_utf8(bytes).is_ok();
        let path = self.blob_path(&digest);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = self.objects.join("tmp").join(format!(
            "{}.{}.{}.tmp",
            digest.replace(':', "-"),
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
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
        self.conn.execute(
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

    pub fn artifact_kind_map(&self) -> Result<BTreeMap<String, String>> {
        let mut statement = self
            .conn
            .prepare("SELECT digest, artifact_kind FROM artifacts WHERE artifact_kind IS NOT NULL")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()
            .map_err(Into::into)
    }

    pub(crate) fn blob_info(&self, digest: &str) -> Result<Option<BlobInfo>> {
        let row: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT size_bytes, encoding FROM artifacts WHERE digest=?1",
                (digest,),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        let Some((size, encoding)) = row else {
            return Ok(None);
        };
        let path = self.blob_path(digest);
        let metadata = fs::metadata(&path).map_err(|err| {
            CoreError::Storage(format!(
                "artifact {digest} is indexed but its object {} is unreadable: {err}",
                path.display()
            ))
        })?;
        if metadata.len() != size as u64 {
            return Err(CoreError::Storage(format!(
                "artifact {digest} size mismatch: index {size}, object {}",
                metadata.len()
            )));
        }
        Ok(Some(BlobInfo {
            size: size as u64,
            is_utf8: encoding == "utf-8",
            path,
        }))
    }

    pub(crate) fn blob_is_char_boundary(&self, info: &BlobInfo, offset: u64) -> Result<bool> {        if offset == 0 || offset == info.size {
            return Ok(true);
        }
        if offset > info.size {
            return Ok(false);
        }
        let mut file = File::open(&info.path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut byte = [0u8; 1];
        file.read_exact(&mut byte)?;
        Ok((byte[0] & 0b1100_0000) != 0b1000_0000)
    }

    /// Generic idempotency record lookup. `scope` is a stable key such as a
    /// workspace handle (open) or project id (close/promote).
    pub fn idempotency_get(
        &self,
        scope: &str,
        operation: &str,
        key: &str,
    ) -> Result<Option<(String, i64, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT request_digest, status_code, result_json FROM idempotency
                 WHERE project_id=?1 AND operation=?2 AND idempotency_key=?3",
                (scope, operation, key),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .ok())
    }

    pub fn idempotency_put(
        &mut self,
        scope: &str,
        operation: &str,
        key: &str,
        request_digest: &str,
        status_code: u16,
        result: &serde_json::Value,
    ) -> Result<()> {
        self.idempotency_put_raw(
            scope,
            operation,
            key,
            request_digest,
            status_code,
            &result.to_string(),
        )
    }

    /// Same as [`Store::idempotency_put`] for a caller that already holds the
    /// serialized result.
    pub fn idempotency_put_raw(
        &mut self,
        scope: &str,
        operation: &str,
        key: &str,
        request_digest: &str,
        status_code: u16,
        result_json: &str,
    ) -> Result<()> {
        Self::insert_idempotency(
            &self.conn,
            scope,
            operation,
            key,
            request_digest,
            status_code,
            result_json,
        )
    }

    /// Transaction-scoped variant: the idempotency row joins the caller's
    /// transaction instead of opening a second write path.
    pub fn idempotency_put_tx(
        tx: &rusqlite::Transaction<'_>,
        scope: &str,
        operation: &str,
        key: &str,
        request_digest: &str,
        status_code: u16,
        result_json: &str,
    ) -> Result<()> {
        Self::insert_idempotency(
            tx,
            scope,
            operation,
            key,
            request_digest,
            status_code,
            result_json,
        )
    }

    fn insert_idempotency(
        connection: &rusqlite::Connection,
        scope: &str,
        operation: &str,
        key: &str,
        request_digest: &str,
        status_code: u16,
        result_json: &str,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO idempotency
             (project_id, operation, idempotency_key, request_digest, status_code, result_json, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(project_id, operation, idempotency_key) DO NOTHING",
            (
                scope,
                operation,
                key,
                request_digest,
                status_code as i64,
                result_json,
                now_unix(),
            ),
        )?;
        Ok(())
    }

    pub(crate) fn read_blob(&self, digest: &str) -> Result<Option<Vec<u8>>> {
        let Some(info) = self.blob_info(digest)? else {
            return Ok(None);
        };
        let bytes = fs::read(&info.path)?;
        Ok(Some(bytes))
    }

    /// Public read-only CAS access for acceptance tests and review surfaces.
    /// The bytes are still integrity-checked against the recorded size.
    pub fn read_blob_bytes(&self, digest: &str) -> Result<Option<Vec<u8>>> {
        self.read_blob(digest)
    }

    pub fn blob_exists(&self, digest: &str) -> Result<bool> {
        Ok(self.blob_info(digest)?.is_some())
    }

    pub fn blob_size(&self, digest: &str) -> Result<Option<u64>> {
        Ok(self.blob_info(digest)?.map(|info| info.size))
    }

    /// Reference an existing blob from a non-evidence owner (for example a
    /// retained native trace capture). Referencing never copies bytes; it makes
    /// retention and review able to see that the artifact is still in use.
    pub fn reference_artifact(
        &mut self,
        owner_type: &str,
        owner_id: &str,
        digest: &str,
    ) -> Result<()> {
        validate::require_non_empty("owner_type", owner_type)?;
        validate::require_non_empty("owner_id", owner_id)?;
        validate::require_digest("digest", digest)?;
        if !self.blob_exists(digest)? {
            return Err(CoreError::not_found(format!(
                "artifact {digest} is not in the content-addressed store"
            )));
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO artifact_refs (owner_type, owner_id, digest)
             VALUES (?1, ?2, ?3)",
            (owner_type, owner_id, digest),
        )?;
        Ok(())
    }

    pub fn has_artifact_ref(
        &self,
        owner_type: &str,
        owner_id: &str,
        digest: &str,
    ) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM artifact_refs
             WHERE owner_type=?1 AND owner_id=?2 AND digest=?3",
            (owner_type, owner_id, digest),
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    fn blob_path(&self, digest: &str) -> PathBuf {
        let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
        let (prefix, rest) = hex.split_at(2.min(hex.len()));
        self.objects.join("sha256").join(prefix).join(rest)
    }

    /// Resolve a backend-local ID to the entity that claims it. Backend IDs are
    /// never public identity; this is the only supported lookup.
    pub fn backend_mapping(
        &self,
        project_id: &str,
        snapshot_id: &str,
        adapter_id: &str,
        run_id: &str,
        backend_id: &str,
    ) -> Result<Option<String>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            if let Some(found) = reader.backend_mapping(adapter_id, run_id, backend_id)? {
                return Ok(Some(found));
            }
        } else if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph
                .backend_mappings
                .get(&(
                    adapter_id.to_string(),
                    run_id.to_string(),
                    backend_id.to_string(),
                ))
                .cloned());
        }
        Ok(self
            .conn
            .query_row(
                "SELECT entity_id FROM backend_mappings
                 WHERE project_id=?1 AND snapshot_id=?2 AND adapter_id=?3 AND run_id=?4 AND backend_id=?5",
                (project_id, snapshot_id, adapter_id, run_id, backend_id),
                |row| row.get(0),
            )
            .ok())
    }

    pub fn find_entity_by_qualified_name(
        &self,
        project_id: &str,
        snapshot_id: &str,
        qualified_name: &str,
    ) -> Result<Option<serde_json::Value>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            if let Some(found) = reader.find_by_qualified_name(qualified_name)? {
                return Ok(Some(found));
            }
        } else if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph
                .entities
                .values()
                .find(|entity| entity["qualified_name"].as_str() == Some(qualified_name))
                .cloned());
        }
        let row: Option<(String, String, String, String, String, String, i64, String)> = self
            .conn
            .query_row(
                "SELECT entity_id, payload_json, config_digest, kind, language, qualified_name, external, role
                 FROM entities
                 WHERE project_id=?1 AND snapshot_id=?2 AND qualified_name=?3
                 ORDER BY entity_id LIMIT 1",
                (project_id, snapshot_id, qualified_name),
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                },
            )
            .ok();
        row.map(
            |(entity_id, stored, config, kind, language, name, external, role)| {
                payload::decode_entity_payload(
                    project_id,
                    snapshot_id,
                    &entity_id,
                    &config,
                    &kind,
                    &language,
                    &name,
                    external,
                    &role,
                    &stored,
                )
            },
        )
        .transpose()
    }

    pub fn relation_kinds(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<std::collections::BTreeSet<String>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            let mut kinds = reader.relation_kinds();
            let mut statement = self.conn.prepare(
                "SELECT DISTINCT kind FROM relations WHERE project_id=?1 AND snapshot_id=?2",
            )?;
            let rows = statement.query_map((project_id, snapshot_id), |row| row.get::<_, String>(0))?;
            for row in rows {
                kinds.insert(row?);
            }
            return Ok(kinds);
        }
        if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph
                .relations
                .values()
                .filter_map(|relation| relation["kind"].as_str().map(str::to_string))
                .collect());
        }
        let mut statement = self.conn.prepare(
            "SELECT DISTINCT kind FROM relations WHERE project_id=?1 AND snapshot_id=?2",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<std::collections::BTreeSet<String>>>()?)
    }

    /// Stored relation payloads in a snapshot, ordered by id. Used by query
    /// projections and by acceptance tests that must inspect the exact
    /// resolution/basis of each edge.
    pub fn relation_payloads(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<serde_json::Value>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            let mut values = Vec::new();
            reader.for_each_relation(|_, value| {
                values.push(value);
                Ok(())
            })?;
            let mut statement = self.conn.prepare(
                "SELECT relation_id, payload_json, config_digest, source_id, target_id, kind, basis, resolution
                 FROM relations
                 WHERE project_id=?1 AND snapshot_id=?2 ORDER BY relation_id",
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
                values.push(payload::decode_relation_payload(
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
            values.sort_by(|left, right| {
                left["id"].as_str().cmp(&right["id"].as_str())
            });
            return Ok(values);
        }
        if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph.relations.values().cloned().collect());
        }
        let mut statement = self.conn.prepare(
            "SELECT relation_id, payload_json, config_digest, source_id, target_id, kind, basis, resolution
             FROM relations
             WHERE project_id=?1 AND snapshot_id=?2 ORDER BY relation_id",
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
            let (relation_id, stored, config, source, target, kind, basis, resolution) = row?;
            values.push(payload::decode_relation_payload(
                project_id,
                snapshot_id,
                &relation_id,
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

    /// Stored evidence payloads in a snapshot, ordered by id.
    pub fn evidence_payloads(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<serde_json::Value>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            let mut values = Vec::new();
            reader.for_each_evidence(|_, value| {
                values.push(value);
                Ok(())
            })?;
            let mut statement = self.conn.prepare(
                "SELECT evidence_id, payload_json, config_digest, kind, artifact_digest, coverage_json, freshness
                 FROM evidence
                 WHERE project_id=?1 AND snapshot_id=?2 ORDER BY evidence_id",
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
                values.push(payload::decode_evidence_payload(
                    project_id,
                    snapshot_id,
                    &id,
                    &config,
                    &kind,
                    &artifact,
                    &coverage,
                    &freshness,
                    &stored,
                )?);
            }
            values.sort_by(|left, right| {
                left["id"].as_str().cmp(&right["id"].as_str())
            });
            return Ok(values);
        }
        if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph.evidence.values().cloned().collect());
        }
        let mut statement = self.conn.prepare(
            "SELECT evidence_id, payload_json, config_digest, kind, artifact_digest, coverage_json, freshness
             FROM evidence
             WHERE project_id=?1 AND snapshot_id=?2 ORDER BY evidence_id",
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
        let mut values = Vec::new();
        for row in rows {
            let (evidence_id, stored, config, kind, artifact, coverage, freshness) = row?;
            values.push(payload::decode_evidence_payload(
                project_id,
                snapshot_id,
                &evidence_id,
                &config,
                &kind,
                &artifact,
                &coverage,
                &freshness,
                &stored,
            )?);
        }
        Ok(values)
    }

    pub fn entity_ids(&self, project_id: &str, snapshot_id: &str) -> Result<Vec<String>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            let mut ids = reader.entity_ids()?;
            let mut statement = self.conn.prepare(
                "SELECT entity_id FROM entities WHERE project_id=?1 AND snapshot_id=?2 ORDER BY entity_id",
            )?;
            let rows = statement.query_map((project_id, snapshot_id), |row| row.get::<_, String>(0))?;
            for row in rows {
                ids.push(row?);
            }
            ids.sort();
            ids.dedup();
            return Ok(ids);
        }
        if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph.entities.keys().cloned().collect());
        }
        let mut statement = self.conn.prepare(
            "SELECT entity_id FROM entities WHERE project_id=?1 AND snapshot_id=?2 ORDER BY entity_id",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// Entity counts by language for one snapshot. Used by the session status
    /// entry; it is a projection of stored facts, not a capability claim.
    pub fn language_counts(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<(String, u64)>> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            let mut counts: BTreeMap<String, u64> =
                reader.language_counts().into_iter().collect();
            let mut statement = self.conn.prepare(
                "SELECT language, COUNT(*) FROM entities
                 WHERE project_id=?1 AND snapshot_id=?2
                 GROUP BY language ORDER BY language",
            )?;
            let rows = statement.query_map((project_id, snapshot_id), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })?;
            for row in rows {
                let (language, count) = row?;
                *counts.entry(language).or_default() += count;
            }
            return Ok(counts.into_iter().collect());
        }
        if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            let mut counts: BTreeMap<String, u64> = BTreeMap::new();
            for entity in graph.entities.values() {
                if let Some(language) = entity["language"].as_str() {
                    *counts.entry(language.to_string()).or_default() += 1;
                }
            }
            return Ok(counts.into_iter().collect());
        }
        let mut statement = self.conn.prepare(
            "SELECT language, COUNT(*) FROM entities
             WHERE project_id=?1 AND snapshot_id=?2
             GROUP BY language ORDER BY language",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<(String, u64)>>>()?)
    }

    /// Registered project ids, for single-project read-only bridges. The
    /// caller still has to resolve an explicit project when more than one
    /// exists.
    pub fn list_projects(&self) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare("SELECT project_id FROM projects ORDER BY project_id")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// Active workspace root registered for a project. Used by the read-only
    /// MCP status/review surface; arbitrary caller paths are never accepted.
    pub fn active_project_root(&self, project_id: &str) -> Result<Option<PathBuf>> {
        let path: Option<String> = self
            .conn
            .query_row(
                "SELECT root_path FROM project_roots
                 WHERE project_id=?1 AND active=1
                 ORDER BY last_seen DESC LIMIT 1",
                (project_id,),
                |row| row.get(0),
            )
            .ok();
        Ok(path.map(PathBuf::from))
    }

    /// Latest snapshot registered for a project. This is a convenience for
    /// inspection; analysis tools must still pass an explicit snapshot id.
    pub fn latest_snapshot_id(&self, project_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT snapshot_id FROM snapshots WHERE project_id=?1 ORDER BY rowid DESC LIMIT 1",
                (project_id,),
                |row| row.get(0),
            )
            .ok())
    }

    pub fn snapshot_manifest_digest(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT manifest_artifact FROM snapshots WHERE project_id=?1 AND snapshot_id=?2",
                (project_id, snapshot_id),
                |row| row.get(0),
            )
            .ok())
    }

    pub fn snapshot_payload(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<serde_json::Value>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT payload_format, payload_json FROM snapshots
                 WHERE project_id=?1 AND snapshot_id=?2",
                (project_id, snapshot_id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        row.map(|(format, payload_json)| {
            self.snapshot_payload_from_row(project_id, snapshot_id, &format, &payload_json)
        })
        .transpose()
    }

    /// Latest revision id and revision number for every row of one
    /// project-scoped revision table.
    pub fn latest_revision_ids(
        &self,
        project_id: &str,
        table: RevisionTable,
    ) -> Result<Vec<(String, i64)>> {
        let sql = format!(
            "SELECT {id}, MAX(revision) FROM {table}
             WHERE project_id=?1 GROUP BY {id} ORDER BY {id}",
            id = table.id_column(),
            table = table.table()
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map((project_id,), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Payloads of the latest revision for every row of one project-scoped
    /// revision table.
    pub fn latest_revision_rows(
        &self,
        project_id: &str,
        table: RevisionTable,
    ) -> Result<Vec<Value>> {
        let sql = format!(
            "SELECT payload_json FROM {table} t
             WHERE project_id=?1 AND revision=(SELECT MAX(revision) FROM {table} u
                 WHERE u.project_id=t.project_id AND u.{id}=t.{id})
             ORDER BY {id}",
            id = table.id_column(),
            table = table.table()
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map((project_id,), |row| row.get::<_, String>(0))?;
        let mut values = Vec::new();
        for row in rows {
            values.push(serde_json::from_str(&row?).map_err(|err| {
                CoreError::Storage(format!("{} payload corrupt: {err}", table.table()))
            })?);
        }
        Ok(values)
    }

    /// Payload of one exact revision.
    pub fn latest_revision_payload(
        &self,
        project_id: &str,
        table: RevisionTable,
        id: &str,
        revision: i64,
    ) -> Result<Option<Value>> {
        let sql = format!(
            "SELECT payload_json FROM {table} WHERE project_id=?1 AND {id}=?2 AND revision=?3",
            id = table.id_column(),
            table = table.table()
        );
        let payload: Option<String> = self
            .conn
            .query_row(&sql, (project_id, id, revision), |row| row.get(0))
            .ok();
        payload
            .map(|text| {
                serde_json::from_str(&text).map_err(|err| {
                    CoreError::Storage(format!("{} payload corrupt: {err}", table.table()))
                })
            })
            .transpose()
    }

    /// Path -> blob digest for one snapshot, ordered by path.
    pub fn snapshot_file_digests(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<BTreeMap<String, String>> {
        let mut statement = self.conn.prepare(
            "SELECT path,blob_digest FROM files
             WHERE project_id=?1 AND snapshot_id=?2 ORDER BY path",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?)
    }

    /// Path -> stored metadata for one snapshot, ordered by path.
    pub fn snapshot_file_metadata(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<BTreeMap<String, SnapshotFileMeta>> {
        let mut statement = self.conn.prepare(
            "SELECT path,blob_digest,size_bytes,executable FROM files
             WHERE project_id=?1 AND snapshot_id=?2 ORDER BY path",
        )?;
        let rows = statement.query_map((project_id, snapshot_id), |row| {
            Ok((
                row.get::<_, String>(0)?,
                SnapshotFileMeta {
                    blob_digest: row.get(1)?,
                    size_bytes: row.get::<_, i64>(2)?.max(0) as u64,
                    executable: row.get::<_, i64>(3)? == 1,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?)
    }

    pub fn entity_snapshot_id(
        &self,
        project_id: &str,
        entity_id: &str,
    ) -> Result<Option<String>> {
        let snapshots: Vec<String> = {
            let mut statement = self.conn.prepare(
                "SELECT snapshot_id FROM snapshots WHERE project_id=?1 ORDER BY rowid DESC",
            )?;
            let rows = statement.query_map((project_id,), |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for snapshot_id in snapshots {
            if let Some(reader) = self.graph_reader(project_id, &snapshot_id)? {
                if reader.contains_entity(entity_id)? {
                    return Ok(Some(snapshot_id));
                }
                let exists: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT entity_id FROM entities
                         WHERE project_id=?1 AND snapshot_id=?2 AND entity_id=?3",
                        (project_id, &snapshot_id, entity_id),
                        |row| row.get(0),
                    )
                    .ok();
                if exists.is_some() {
                    return Ok(Some(snapshot_id));
                }
            } else if let Some(graph) = self.graph_snapshot(project_id, &snapshot_id)? {
                if graph.entities.contains_key(entity_id) {
                    return Ok(Some(snapshot_id));
                }
            } else {
                let exists: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT entity_id FROM entities
                         WHERE project_id=?1 AND snapshot_id=?2 AND entity_id=?3",
                        (project_id, &snapshot_id, entity_id),
                        |row| row.get(0),
                    )
                    .ok();
                if exists.is_some() {
                    return Ok(Some(snapshot_id));
                }
            }
        }
        Ok(None)
    }

    pub fn entity_exists(
        &self,
        project_id: &str,
        snapshot_id: &str,
        entity_id: &str,
    ) -> Result<bool> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            if reader.contains_entity(entity_id)? {
                return Ok(true);
            }
        } else if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph.entities.contains_key(entity_id));
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM entities WHERE project_id=?1 AND snapshot_id=?2 AND entity_id=?3)",
            (project_id, snapshot_id, entity_id),
            |row| row.get::<_, i64>(0),
        )? != 0)
    }

    pub fn evidence_exists(
        &self,
        project_id: &str,
        snapshot_id: &str,
        evidence_id: &str,
    ) -> Result<bool> {
        if let Some(reader) = self.graph_reader(project_id, snapshot_id)? {
            if reader.evidence(evidence_id)?.is_some() {
                return Ok(true);
            }
        } else if let Some(graph) = self.graph_snapshot(project_id, snapshot_id)? {
            return Ok(graph.evidence.contains_key(evidence_id));
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM evidence WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3)",
            (project_id, snapshot_id, evidence_id),
            |row| row.get::<_, i64>(0),
        )? != 0)
    }

    /// Introspection for acceptance evidence: whether a table exists in this
    /// schema version. It does not create or mutate anything.
    pub fn table_exists(&self, table: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            (table,),
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn job_count(&self, project_id: &str) -> Result<u64> {
        let value: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM jobs WHERE project_id=?1",
            (project_id,),
            |row| row.get(0),
        )?;
        Ok(value.max(0) as u64)
    }

    pub fn snapshot_count(&self, project_id: &str) -> Result<u64> {
        let value: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM snapshots WHERE project_id=?1",
            (project_id,),
            |row| row.get(0),
        )?;
        Ok(value.max(0) as u64)
    }

    /// Number of ChangeSet identities in a project. Used to assert that a
    /// rejected plan/prepare path produced no ChangeSet side effect.
    pub fn changeset_count(&self, project_id: &str) -> Result<u64> {
        let value: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT changeset_id) FROM changesets WHERE project_id=?1",
            (project_id,),
            |row| row.get(0),
        )?;
        Ok(value.max(0) as u64)
    }

    /// Persist the provenance of one index run. This is separate from the
    /// snapshot because capture happens before parsing.
    pub fn insert_index_run(&mut self, record: &serde_json::Value) -> Result<()> {
        let field = |key: &str| record.get(key);
        let empty = serde_json::json!({});
        let encode = |value: Option<&serde_json::Value>| {
            serde_json::to_string(value.unwrap_or(&empty)).unwrap_or_else(|_| "{}".to_string())
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO index_runs
             (project_id, snapshot_id, run_id, cli_commit, cli_dirty, helper_commit,
              helper_dirty, export_schema, index_config_json, parse_json, transport_json,
              coverage_json, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            (
                field("project_id").and_then(|v| v.as_str()).unwrap_or(""),
                field("snapshot_id").and_then(|v| v.as_str()).unwrap_or(""),
                field("run_id").and_then(|v| v.as_str()).unwrap_or(""),
                field("cli_commit").and_then(|v| v.as_str()),
                if field("cli_dirty").and_then(|v| v.as_bool()).unwrap_or(false) {
                    1
                } else {
                    0
                },
                field("helper_commit").and_then(|v| v.as_str()),
                field("helper_dirty")
                    .and_then(|v| v.as_bool())
                    .map(|value| if value { 1 } else { 0 }),
                field("export_schema").and_then(|v| v.as_str()),
                encode(field("index_config")),
                encode(field("parse")),
                encode(field("transport")),
                encode(field("coverage")),
                now_unix(),
            ),
        )?;
        Ok(())
    }

    /// Append one authenticated-access audit row. The caller treats a failure
    /// as best effort: it never changes the HTTP response.
    pub fn record_access(
        &mut self,
        principal_id: &str,
        principal_name: &str,
        method: &str,
        path: &str,
        project_id: Option<&str>,
        status: u16,
        duration_ms: u64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO access_audit
             (at, principal_id, principal_name, method, path, project_id, status, duration_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            (
                now_unix(),
                principal_id,
                principal_name,
                method,
                path,
                project_id,
                status as i64,
                duration_ms as i64,
            ),
        )?;
        Ok(())
    }

    /// Oldest access-audit sequence still inside the retained window.
    ///
    /// `None` means no retention run has pruned anything; callers fall back to
    /// `MIN(sequence)` so the first read of an unpruned ledger is unaffected.
    pub fn access_audit_watermark(&self) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT oldest_sequence FROM access_audit_retention WHERE id=1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .ok())
    }

    /// Read access-audit rows after a sequence cursor.
    pub fn list_access_audit(&self, after_sequence: i64, limit: usize) -> Result<serde_json::Value> {
        let limit = limit.clamp(1, 500);
        let oldest_sequence = match self.access_audit_watermark()? {
            Some(watermark) => watermark,
            None => self.conn.query_row(
                "SELECT COALESCE(MIN(sequence), 0) FROM access_audit",
                [],
                |row| row.get::<_, i64>(0),
            )?,
        };
        let mut statement = self.conn.prepare(
            "SELECT sequence, at, principal_id, principal_name, method, path, project_id, status, duration_ms
             FROM access_audit WHERE sequence > ?1 ORDER BY sequence LIMIT ?2",
        )?;
        let rows = statement.query_map((after_sequence, limit as i64), |row| {
            Ok(serde_json::json!({
                "sequence": row.get::<_, i64>(0)?,
                "at": row.get::<_, i64>(1)?,
                "principal_id": row.get::<_, String>(2)?,
                "principal_name": row.get::<_, String>(3)?,
                "method": row.get::<_, String>(4)?,
                "path": row.get::<_, String>(5)?,
                "project_id": row.get::<_, Option<String>>(6)?,
                "status": row.get::<_, i64>(7)?,
                "duration_ms": row.get::<_, i64>(8)?,
            }))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        let next = entries
            .last()
            .and_then(|entry| entry["sequence"].as_i64())
            .unwrap_or(after_sequence);
        let truncated = entries.len() == limit;
        let resync_required = after_sequence.saturating_add(1) < oldest_sequence;
        Ok(serde_json::json!({
            "schema_version": "1.1",
            "after_sequence": after_sequence,
            "oldest_sequence": oldest_sequence,
            "resync_required": resync_required,
            "entries": entries,
            "count": entries.len(),
            "next_after_sequence": next,
            "truncated": truncated,
        }))
    }

    /// Export and delete access-audit rows older than `before_at`.
    ///
    /// `export_dir` is required for an apply so the append-only audit record is
    /// never silently discarded. The watermark only moves forward and lets
    /// readers ask for a resync instead of receiving an apparently complete
    /// page that skipped pruned history.
    pub fn prune_access_before(
        &mut self,
        before_at: i64,
        export_dir: Option<&Path>,
        dry_run: bool,
    ) -> Result<serde_json::Value> {
        let candidate_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM access_audit WHERE at < ?1",
            (before_at,),
            |row| row.get(0),
        )?;
        let current_watermark = self.access_audit_watermark()?.unwrap_or_else(|| {
            self.conn
                .query_row(
                    "SELECT COALESCE(MIN(sequence), 0) FROM access_audit",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap_or(0)
        });
        if dry_run || candidate_count == 0 {
            return Ok(serde_json::json!({
                "dry_run": dry_run,
                "before_at": before_at,
                "candidate_count": candidate_count,
                "deleted_count": 0,
                "export_path": serde_json::Value::Null,
                "export_digest": serde_json::Value::Null,
                "oldest_sequence": current_watermark,
            }));
        }
        let export_dir = export_dir.ok_or_else(|| {
            CoreError::invalid("access-audit prune requires an export directory")
        })?;
        fs::create_dir_all(export_dir)?;
        let run_id = format!(
            "audit.{}",
            hash::short_bytes(
                format!("{before_at}:{}:{}", now_unix(), std::process::id()).as_bytes(),
                16
            )
        );
        let export_path = export_dir.join(format!("access-audit-{run_id}.ndjson"));
        let tx = self.conn.transaction()?;
        let mut body = Vec::new();
        {
            let mut statement = tx.prepare(
                "SELECT sequence, at, principal_id, principal_name, method, path, project_id, status, duration_ms
                 FROM access_audit WHERE at < ?1 ORDER BY sequence",
            )?;
            let mut rows = statement.query((before_at,))?;
            while let Some(row) = rows.next()? {
                let entry = serde_json::json!({
                    "sequence": row.get::<_, i64>(0)?,
                    "at": row.get::<_, i64>(1)?,
                    "principal_id": row.get::<_, String>(2)?,
                    "principal_name": row.get::<_, String>(3)?,
                    "method": row.get::<_, String>(4)?,
                    "path": row.get::<_, String>(5)?,
                    "project_id": row.get::<_, Option<String>>(6)?,
                    "status": row.get::<_, i64>(7)?,
                    "duration_ms": row.get::<_, i64>(8)?,
                });
                serde_json::to_writer(&mut body, &entry)
                    .map_err(|error| CoreError::Storage(format!("audit export: {error}")))?;
                body.push(b'\n');
            }
        }
        let export_digest = hash::digest_bytes(&body);
        fs::write(&export_path, &body)?;
        fs::write(
            export_path.with_extension("ndjson.sha256"),
            format!("{export_digest}  {}\n", export_path.display()),
        )?;
        let max_before: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sequence), 0) FROM access_audit",
            [],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM access_audit WHERE at < ?1", (before_at,))?;
        let remaining: i64 = tx.query_row(
            "SELECT COALESCE(MIN(sequence), 0) FROM access_audit",
            [],
            |row| row.get(0),
        )?;
        let computed_watermark = if remaining == 0 {
            max_before + 1
        } else {
            remaining
        };
        let next_watermark = current_watermark.max(computed_watermark);
        tx.execute(
            "INSERT INTO access_audit_retention (id, oldest_sequence, updated_at)
             VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
                 oldest_sequence = MAX(access_audit_retention.oldest_sequence, excluded.oldest_sequence),
                 updated_at = excluded.updated_at",
            (next_watermark, now_unix()),
        )?;
        tx.commit()?;
        Ok(serde_json::json!({
            "dry_run": false,
            "before_at": before_at,
            "candidate_count": candidate_count,
            "deleted_count": candidate_count,
            "export_path": export_path.to_string_lossy(),
            "export_digest": export_digest,
            "oldest_sequence": next_watermark,
        }))
    }

    // ---- maintenance retention -------------------------------------------

    /// Total runtime metric samples and state intervals across legacy rows and
    /// compressed chunks.
    pub fn runtime_sample_counts(&self, project_id: &str, run_id: &str) -> Result<(i64, i64)> {
        let manifest_run: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT artifact_format, artifact_digest FROM runtime_runs
                 WHERE project_id=?1 AND run_id=?2",
                (project_id, run_id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        if let Some((format, Some(digest))) = manifest_run {
            if format == "manifest-v2" {
                if let Some(manifest) = self.read_manifest_blob(&digest)? {
                    let counts = &manifest.summaries["counts"];
                    return Ok((
                        counts["metric_samples"].as_i64().unwrap_or(0),
                        counts["state_intervals"].as_i64().unwrap_or(0),
                    ));
                }
            }
        }
        let legacy_samples: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM runtime_metric_samples WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
            |row| row.get(0),
        )?;
        let chunk_samples: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(sample_count),0) FROM runtime_metric_chunks
             WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
            |row| row.get(0),
        )?;
        let legacy_intervals: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM runtime_metric_samples
             WHERE project_id=?1 AND run_id=?2 AND end_ns IS NOT NULL",
            (project_id, run_id),
            |row| row.get(0),
        )?;
        let chunk_intervals: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(c.sample_count),0)
             FROM runtime_metric_chunks c
             JOIN runtime_metrics m
               ON m.project_id=c.project_id AND m.run_id=c.run_id AND m.metric_id=c.metric_id
             WHERE c.project_id=?1 AND c.run_id=?2 AND m.kind='state'",
            (project_id, run_id),
            |row| row.get(0),
        )?;
        Ok((
            legacy_samples + chunk_samples,
            legacy_intervals + chunk_intervals,
        ))
    }

    pub fn runtime_span_chunk_payloads(
        &self,
        project_id: &str,
        run_id: &str,
    ) -> Result<Vec<Vec<u8>>> {
        let mut statement = self.conn.prepare(
            "SELECT payload FROM runtime_span_chunks
             WHERE project_id=?1 AND run_id=?2 ORDER BY chunk_seq",
        )?;
        let rows = statement
            .query_map((project_id, run_id), |row| row.get::<_, Vec<u8>>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn runtime_link_chunk_payloads(
        &self,
        project_id: &str,
        run_id: &str,
    ) -> Result<Vec<Vec<u8>>> {
        let mut statement = self.conn.prepare(
            "SELECT payload FROM runtime_link_chunks
             WHERE project_id=?1 AND run_id=?2 ORDER BY chunk_seq",
        )?;
        let rows = statement
            .query_map((project_id, run_id), |row| row.get::<_, Vec<u8>>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn maintenance_row_counts(&self) -> Result<Value> {
        let mut counts = serde_json::Map::new();
        for (name, table) in [
            ("snapshots", "snapshots"),
            ("runtime_runs", "runtime_runs"),
            ("access_audit", "access_audit"),
            ("index_runs", "index_runs"),
            ("jobs", "jobs"),
            ("idempotency", "idempotency"),
            ("retention_runs", "retention_runs"),
            ("storage_runs", "storage_runs"),
        ] {
            let count: i64 =
                self.conn
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })?;
            counts.insert(name.to_string(), json!(count));
        }
        Ok(Value::Object(counts))
    }

    /// Oldest `access_audit.at` and `runtime_runs.created_at`, if present.
    pub fn maintenance_oldest(&self) -> Result<(Option<i64>, Option<i64>)> {
        let audit = self.conn.query_row(
            "SELECT MIN(at) FROM access_audit",
            [],
            |row| row.get::<_, Option<i64>>(0),
        )?;
        let runtime = self.conn.query_row(
            "SELECT MIN(created_at) FROM runtime_runs",
            [],
            |row| row.get::<_, Option<i64>>(0),
        )?;
        Ok((audit, runtime))
    }

    pub fn recent_storage_runs(&self, limit: usize) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(
            "SELECT run_id, kind, project_id, dry_run, deleted_count, freed_bytes, details_json, created_at
             FROM storage_runs ORDER BY created_at DESC, run_id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map((limit as i64,), |row| {
            let details: String = row.get(6)?;
            Ok(json!({
                "run_id": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "project_id": row.get::<_, Option<String>>(2)?,
                "dry_run": row.get::<_, i64>(3)? != 0,
                "deleted_count": row.get::<_, i64>(4)?,
                "freed_bytes": row.get::<_, i64>(5)?,
                "details": serde_json::from_str::<Value>(&details).unwrap_or(Value::Null),
                "created_at": row.get::<_, i64>(7)?,
            }))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn insert_storage_run(
        &mut self,
        run_id: &str,
        kind: &str,
        project_id: Option<&str>,
        dry_run: bool,
        deleted_count: i64,
        freed_bytes: i64,
        details_json: &str,
        created_at: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO storage_runs
             (run_id, kind, project_id, dry_run, deleted_count, freed_bytes, details_json, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            (
                run_id,
                kind,
                project_id,
                dry_run as i64,
                deleted_count,
                freed_bytes,
                details_json,
                created_at,
            ),
        )?;
        Ok(())
    }

    /// Runtime runs older than `cutoff`, with the fields retention needs.
    pub fn runtime_run_candidates(&self, project_id: &str, cutoff: i64) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare(
            "SELECT run_id, snapshot_id, created_at, artifact_digest
             FROM runtime_runs WHERE project_id=?1 AND created_at < ?2
             ORDER BY created_at, run_id",
        )?;
        let rows = statement.query_map((project_id, cutoff), |row| {
            Ok(json!({
                "run_id": row.get::<_, String>(0)?,
                "snapshot_id": row.get::<_, Option<String>>(1)?,
                "created_at": row.get::<_, i64>(2)?,
                "artifact_digest": row.get::<_, Option<String>>(3)?,
            }))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// References that keep a runtime run's evidence/relations alive.
    pub fn runtime_run_reference_reasons(
        &self,
        project_id: &str,
        run_id: &str,
        evidence_id: &str,
        artifact_digest: Option<&str>,
    ) -> Result<Vec<String>> {
        let mut reasons = Vec::new();
        let pinned: i64 = if let Some(digest) = artifact_digest {
            self.conn.query_row(
                "SELECT COUNT(*) FROM retention_pins
                 WHERE project_id=?1 AND kind='object' AND target=?2",
                (project_id, digest),
                |row| row.get(0),
            )?
        } else {
            0
        };
        if pinned > 0 {
            reasons.push("pinned".to_string());
        }
        let patterns = [run_id.to_string(), evidence_id.to_string()];
        for pattern in &patterns {
            let like = format!("%{pattern}%");
            let claims: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM claims
                 WHERE project_id=?1
                   AND (support_ids_json LIKE ?2 OR counter_ids_json LIKE ?2)",
                (project_id, &like),
                |row| row.get(0),
            )?;
            if claims > 0 {
                reasons.push("claim".to_string());
                break;
            }
        }
        if let Some(digest) = artifact_digest {
            let architectures: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM architectures WHERE project_id=?1 AND artifact_digest=?2",
                (project_id, digest),
                |row| row.get(0),
            )?;
            if architectures > 0 {
                reasons.push("architecture".to_string());
            }
        }
        for pattern in &patterns {
            let like = format!("%{pattern}%");
            let reviews: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM review_reports
                 WHERE project_id=?1 AND output_json LIKE ?2",
                (project_id, &like),
                |row| row.get(0),
            )?;
            if reviews > 0 {
                reasons.push("review_report".to_string());
                break;
            }
        }
        for pattern in &patterns {
            let like = format!("%{pattern}%");
            let jobs: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM jobs WHERE project_id=?1 AND result_ids_json LIKE ?2",
                (project_id, &like),
                |row| row.get(0),
            )?;
            if jobs > 0 {
                reasons.push("job".to_string());
                break;
            }
        }
        for pattern in &patterns {
            let like = format!("%{pattern}%");
            let investigations: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM investigations
                 WHERE project_id=?1
                   AND (facts_json LIKE ?2 OR hypotheses_json LIKE ?2
                        OR experiments_json LIKE ?2 OR conclusions_json LIKE ?2)",
                (project_id, &like),
                |row| row.get(0),
            )?;
            if investigations > 0 {
                reasons.push("investigation".to_string());
                break;
            }
        }
        reasons.sort();
        reasons.dedup();
        Ok(reasons)
    }

    /// Delete one runtime run, its evidence, provenance-only observed
    /// relations and artifact refs. Returns released artifact digests.
    pub fn delete_runtime_run(
        &mut self,
        project_id: &str,
        run_id: &str,
        snapshot_id: Option<&str>,
        evidence_id: &str,
    ) -> Result<Vec<String>> {
        let mut released = Vec::new();
        let tx = self.conn.transaction()?;
        if let Some(snapshot_id) = snapshot_id {
            let evidence_digest: Option<String> = tx
                .query_row(
                    "SELECT artifact_digest FROM evidence
                     WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3",
                    (project_id, snapshot_id, evidence_id),
                    |row| row.get(0),
                )
                .ok();
            if let Some(digest) = evidence_digest {
                released.push(digest);
            }
            let relation_ids: Vec<String> = {
                let mut statement = tx.prepare(
                    "SELECT relation_id FROM relation_evidence
                     WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3",
                )?;
                let rows = statement.query_map((project_id, snapshot_id, evidence_id), |row| {
                    row.get::<_, String>(0)
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            tx.execute(
                "DELETE FROM relation_evidence
                 WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3",
                (project_id, snapshot_id, evidence_id),
            )?;
            for relation_id in relation_ids {
                tx.execute(
                    "DELETE FROM relations
                     WHERE project_id=?1 AND snapshot_id=?2 AND relation_id=?3
                       AND NOT EXISTS (
                           SELECT 1 FROM relation_evidence re
                           WHERE re.project_id=?1 AND re.snapshot_id=?2
                             AND re.relation_id=?3
                       )",
                    (project_id, snapshot_id, &relation_id),
                )?;
            }
            tx.execute(
                "DELETE FROM evidence
                 WHERE project_id=?1 AND snapshot_id=?2 AND evidence_id=?3",
                (project_id, snapshot_id, evidence_id),
            )?;
        }
        if let Ok(Some(digest)) = tx.query_row(
            "SELECT artifact_digest FROM runtime_runs WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
            |row| row.get::<_, Option<String>>(0),
        ) {
            released.push(digest);
        }
        {
            let mut statement = tx.prepare(
                "SELECT digest FROM artifact_refs
                 WHERE (owner_type='evidence' AND owner_id=?1)
                    OR (owner_type='runtime_native' AND owner_id=?2)",
            )?;
            let rows =
                statement.query_map((evidence_id, run_id), |row| row.get::<_, String>(0))?;
            released.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        tx.execute(
            "DELETE FROM artifact_refs
             WHERE owner_type='evidence' AND owner_id=?1",
            (evidence_id,),
        )?;
        tx.execute(
            "DELETE FROM artifact_refs
             WHERE owner_type='runtime_native' AND owner_id=?1",
            (run_id,),
        )?;
        tx.execute(
            "DELETE FROM runtime_runs WHERE project_id=?1 AND run_id=?2",
            (project_id, run_id),
        )?;
        tx.commit()?;
        self.invalidate_graph_cache();
        released.sort();
        released.dedup();
        Ok(released)
    }

    pub fn prune_index_runs_before(
        &mut self,
        project_id: &str,
        cutoff: i64,
        dry_run: bool,
    ) -> Result<(i64, i64)> {
        // Keep the newest row per (project, snapshot); only older rows inside
        // the same snapshot are eligible.
        let predicate = "project_id=?1 AND created_at < ?2
             AND EXISTS (
                 SELECT 1 FROM index_runs newer
                 WHERE newer.project_id=index_runs.project_id
                   AND newer.snapshot_id=index_runs.snapshot_id
                   AND (newer.created_at > index_runs.created_at
                        OR (newer.created_at = index_runs.created_at
                            AND newer.rowid > index_runs.rowid))
             )";
        let candidate_count: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM index_runs WHERE {predicate}"),
            (project_id, cutoff),
            |row| row.get(0),
        )?;
        if !dry_run && candidate_count > 0 {
            self.conn.execute(
                &format!("DELETE FROM index_runs WHERE {predicate}"),
                (project_id, cutoff),
            )?;
        }
        Ok((candidate_count, if dry_run { 0 } else { candidate_count }))
    }

    pub fn prune_terminal_jobs_before(
        &mut self,
        project_id: &str,
        cutoff: i64,
        dry_run: bool,
    ) -> Result<(i64, i64)> {
        let predicate = format!(
            "project_id=?1 AND updated_at < ?2 AND state IN ({TERMINAL_JOB_STATES})"
        );
        let candidate_count: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM jobs WHERE {predicate}"),
            (project_id, cutoff),
            |row| row.get(0),
        )?;
        if !dry_run && candidate_count > 0 {
            self.conn.execute(
                &format!("DELETE FROM jobs WHERE {predicate}"),
                (project_id, cutoff),
            )?;
        }
        Ok((candidate_count, if dry_run { 0 } else { candidate_count }))
    }

    pub fn prune_idempotency_before(
        &mut self,
        project_id: &str,
        cutoff: i64,
        dry_run: bool,
    ) -> Result<(i64, i64)> {
        let candidate_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM idempotency WHERE project_id=?1 AND created_at < ?2",
            (project_id, cutoff),
            |row| row.get(0),
        )?;
        if !dry_run && candidate_count > 0 {
            self.conn.execute(
                "DELETE FROM idempotency WHERE project_id=?1 AND created_at < ?2",
                (project_id, cutoff),
            )?;
        }
        Ok((candidate_count, if dry_run { 0 } else { candidate_count }))
    }

    pub fn count_events_before(&self, project_id: &str, before_sequence: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE project_id=?1 AND sequence < ?2",
            (project_id, before_sequence),
            |row| row.get(0),
        )?)
    }

    pub fn event_watermark(&self, project_id: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT oldest_sequence FROM event_retention WHERE project_id=?1",
                (project_id,),
                |row| row.get(0),
            )
            .ok())
    }

    pub fn object_pins(&self) -> Result<BTreeSet<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT target FROM retention_pins WHERE kind='object'")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<BTreeSet<String>>>()
            .map_err(Into::into)
    }

    pub fn artifact_created_at(&self) -> Result<BTreeMap<String, i64>> {
        let mut statement = self
            .conn
            .prepare("SELECT digest, created_at FROM artifacts")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<BTreeMap<String, i64>>>()
            .map_err(Into::into)
    }

    pub fn artifact_sizes(&self) -> Result<BTreeMap<String, u64>> {
        let mut statement = self
            .conn
            .prepare("SELECT digest, size_bytes FROM artifacts")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut sizes = BTreeMap::new();
        for row in rows {
            let (digest, size) = row?;
            sizes.insert(digest, size.max(0) as u64);
        }
        Ok(sizes)
    }

    /// Blob references sharing one content-addressed object, by source table.
    pub fn shared_blob_references(&self) -> Result<Value> {
        let sizes = self.artifact_sizes()?;
        let summary = |sql: &str| -> Result<Value> {
            let mut statement = self.conn.prepare(sql)?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            let (mut digests, mut refs, mut saved) = (0u64, 0u64, 0u64);
            for row in rows {
                let (digest, count) = row?;
                let count = count.max(1) as u64;
                digests += 1;
                refs += count;
                saved += sizes.get(&digest).copied().unwrap_or(0) * (count - 1);
            }
            Ok(json!({
                "digests": digests,
                "references": refs,
                "saved_bytes": saved,
            }))
        };
        Ok(json!({
            "file_blobs": summary(
                "SELECT blob_digest, COUNT(*) FROM files GROUP BY blob_digest HAVING COUNT(*) > 1"
            )?,
            "evidence_artifacts": summary(
                "SELECT artifact_digest, COUNT(*) FROM evidence GROUP BY artifact_digest HAVING COUNT(*) > 1"
            )?,
        }))
    }

    pub fn begin_immediate(&self) -> Result<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(())
    }

    pub fn commit(&self) -> Result<()> {
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }

    pub fn rollback(&self) -> Result<()> {
        self.conn.execute_batch("ROLLBACK")?;
        Ok(())
    }

    pub fn set_busy_timeout(&self, millis: u64) -> Result<()> {
        self.conn.busy_timeout(Duration::from_millis(millis))?;
        Ok(())
    }

    /// Delete an artifact row unless a foreign key still references it.
    /// Returns true when the row is gone (deleted or already absent).
    pub fn delete_artifact_if_unreferenced(&self, digest: &str) -> Result<bool> {
        match self
            .conn
            .execute("DELETE FROM artifacts WHERE digest=?1", (digest,))
        {
            Ok(_) => Ok(true),
            Err(error) if error.to_string().contains("FOREIGN KEY") => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub fn artifact_exists(&self, digest: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM artifacts WHERE digest=?1)",
            (digest,),
            |row| row.get::<_, i64>(0),
        )? != 0)
    }

    pub fn vacuum(&self) -> Result<()> {
        self.conn.execute_batch("VACUUM;")?;
        Ok(())
    }

    /// Best-effort removal of aged files under `objects/tmp`.
    pub fn prune_object_tmp(&self, cutoff: i64) -> Result<(usize, u64)> {
        let tmp = self.objects.join("tmp");
        let mut removed = 0usize;
        let mut freed = 0u64;
        let Ok(entries) = fs::read_dir(&tmp) else {
            return Ok((0, 0));
        };
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let metadata = entry.metadata()?;
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(i64::MAX);
            if modified >= cutoff {
                continue;
            }
            match fs::remove_file(entry.path()) {
                Ok(()) => {
                    removed += 1;
                    freed += metadata.len();
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok((removed, freed))
    }

    pub fn insert_execution_grant(
        &mut self,
        row: &ExecutionGrantRow,
        scope_json: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO execution_grants
             (project_id,grant_id,kind,workspace_handle,snapshot_id,issued_by,reason,
              scope_json,created_at,expires_at,revoked_at,expires_source,policy_exception,
              renewed_from)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL,?11,?12,?13)",
            (
                &row.project_id,
                &row.grant_id,
                &row.kind,
                &row.workspace_handle,
                row.snapshot_id.as_deref(),
                &row.issued_by,
                &row.reason,
                scope_json,
                row.created_at,
                row.expires_at,
                &row.expires_source,
                row.policy_exception.as_deref(),
                row.renewed_from.as_deref(),
            ),
        )?;
        Ok(())
    }

    pub fn execution_grant(
        &self,
        project_id: &str,
        grant_id: &str,
    ) -> Result<Option<ExecutionGrantRow>> {
        let mut statement = self.conn.prepare(
            "SELECT project_id, grant_id, kind, workspace_handle, snapshot_id, issued_by,
                    reason, created_at, expires_at, revoked_at, expires_source, policy_exception,
                    renewed_from
             FROM execution_grants WHERE project_id=?1 AND grant_id=?2",
        )?;
        let mut rows = statement.query((project_id, grant_id))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(ExecutionGrantRow {
            project_id: row.get(0)?,
            grant_id: row.get(1)?,
            kind: row.get(2)?,
            workspace_handle: row.get(3)?,
            snapshot_id: row.get(4)?,
            issued_by: row.get(5)?,
            reason: row.get(6)?,
            created_at: row.get(7)?,
            expires_at: row.get(8)?,
            revoked_at: row.get(9)?,
            expires_source: row.get(10)?,
            policy_exception: row.get(11)?,
            renewed_from: row.get(12)?,
        }))
    }

    pub fn execution_grants(
        &self,
        project_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ExecutionGrantRow>> {
        let limit = limit.clamp(1, 200) as i64;
        let mut entries = Vec::new();
        if let Some(project_id) = project_id {
            let mut statement = self.conn.prepare(
                "SELECT project_id, grant_id, kind, workspace_handle, snapshot_id, issued_by,
                        reason, created_at, expires_at, revoked_at, expires_source, policy_exception,
                        renewed_from
                 FROM execution_grants WHERE project_id=?1
                 ORDER BY created_at DESC, grant_id LIMIT ?2",
            )?;
            let rows = statement.query_map((project_id, limit), grant_sql_row)?;
            for row in rows {
                entries.push(row?);
            }
        } else {
            let mut statement = self.conn.prepare(
                "SELECT project_id, grant_id, kind, workspace_handle, snapshot_id, issued_by,
                        reason, created_at, expires_at, revoked_at, expires_source, policy_exception,
                        renewed_from
                 FROM execution_grants ORDER BY created_at DESC, grant_id LIMIT ?1",
            )?;
            let rows = statement.query_map((limit,), grant_sql_row)?;
            for row in rows {
                entries.push(row?);
            }
        }
        Ok(entries)
    }

    /// Returns the number of rows revoked (0 when already revoked).
    pub fn revoke_execution_grant(
        &mut self,
        project_id: &str,
        grant_id: &str,
        now: i64,
    ) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE execution_grants SET revoked_at=?1
             WHERE project_id=?2 AND grant_id=?3 AND revoked_at IS NULL",
            (now, project_id, grant_id),
        )?)
    }

    pub fn latest_index_run(
        &self,
        project_id: &str,
        snapshot_id: &str,
    ) -> Result<Option<serde_json::Value>> {
        let mut statement = self.conn.prepare(
            "SELECT cli_commit, cli_dirty, helper_commit, helper_dirty, export_schema,
                    index_config_json, parse_json, transport_json, coverage_json, created_at
             FROM index_runs WHERE project_id=?1 AND snapshot_id=?2
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )?;
        let mut rows = statement.query((project_id, snapshot_id))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let parse_json: String = row.get(6)?;
        let transport_json: String = row.get(7)?;
        let coverage_json: String = row.get(8)?;
        Ok(Some(serde_json::json!({
            "cli_commit": row.get::<_, Option<String>>(0)?,
            "cli_dirty": row.get::<_, i64>(1)? != 0,
            "helper_commit": row.get::<_, Option<String>>(2)?,
            "helper_dirty": row.get::<_, Option<i64>>(3)?.map(|value| value != 0),
            "export_schema": row.get::<_, Option<String>>(4)?,
            "index_config": serde_json::from_str::<serde_json::Value>(&row.get::<_, String>(5)?)
                .unwrap_or_else(|_| serde_json::json!({})),
            "parse": serde_json::from_str::<serde_json::Value>(&parse_json)
                .unwrap_or_else(|_| serde_json::json!({})),
            "transport": serde_json::from_str::<serde_json::Value>(&transport_json)
                .unwrap_or_else(|_| serde_json::json!({})),
            "coverage": serde_json::from_str::<serde_json::Value>(&coverage_json)
                .unwrap_or_else(|_| serde_json::json!({})),
            "created_at": row.get::<_, i64>(9)?,
        })))
    }

    /// Persist a review/structural-diff result and its retention pins in one
    /// transaction, so a failed pin can never leave a readable report without
    /// the snapshots it cites.
    pub fn insert_review_report(
        &mut self,
        project_id: &str,
        base_snapshot_id: &str,
        candidate_snapshot_id: Option<&str>,
        mode: &str,
        output: &Value,
        pins: &[(String, String)],
    ) -> Result<Value> {
        validate::require_id("project_id", project_id)?;
        validate::require_digest("base_snapshot_id", base_snapshot_id)?;
        if let Some(candidate) = candidate_snapshot_id {
            validate::require_digest("candidate_snapshot_id", candidate)?;
        }
        let output_json = serde_json::to_string(output)
            .map_err(|err| CoreError::Storage(format!("review report encode: {err}")))?;
        if output_json.len() > MAX_REVIEW_REPORT_BYTES {
            return Err(CoreError::invalid(format!(
                "review report is {} bytes; the limit is {MAX_REVIEW_REPORT_BYTES} bytes",
                output_json.len()
            )));
        }
        let output_digest = hash::digest_value(output)
            .map_err(|err| CoreError::Storage(format!("review report digest: {err}")))?;
        let (identity_digest, report_id) = review_report_identity(
            base_snapshot_id,
            candidate_snapshot_id,
            mode,
            output,
        )?;
        let created_at = now_unix();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO review_reports
             (project_id,report_id,base_snapshot_id,candidate_snapshot_id,mode,output_digest,output_json,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            (
                project_id,
                &report_id,
                base_snapshot_id,
                candidate_snapshot_id,
                mode,
                &output_digest,
                &output_json,
                created_at,
            ),
        )?;
        for (suffix, target) in pins {
            let pin_id = format!("{report_id}.{suffix}");
            validate::require_id("pin_id", &pin_id)?;
            validate::require_non_empty("pin target", target)?;
            tx.execute(
                "INSERT INTO retention_pins (project_id,pin_id,kind,target,created_at)
                 VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(project_id,pin_id) DO UPDATE SET kind=excluded.kind,target=excluded.target",
                (project_id, &pin_id, "snapshot", target, now_unix()),
            )?;
        }
        tx.commit()?;
        Ok(serde_json::json!({
            "report_id": report_id,
            "identity_digest": identity_digest,
            "output_digest": output_digest,
            "created_at": created_at,
            "size_bytes": output_json.len(),
        }))
    }

    pub fn get_review_report(
        &self,
        project_id: &str,
        report_id: &str,
    ) -> Result<Option<Value>> {
        validate::require_id("project_id", project_id)?;
        validate::require_id("report_id", report_id)?;
        let mut statement = self.conn.prepare(
            "SELECT base_snapshot_id,candidate_snapshot_id,mode,output_digest,output_json,created_at
             FROM review_reports WHERE project_id=?1 AND report_id=?2",
        )?;
        let mut rows = statement.query((project_id, report_id))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let base_snapshot_id: String = row.get(0)?;
        let candidate_snapshot_id: Option<String> = row.get(1)?;
        let mode: String = row.get(2)?;
        let stored_digest: String = row.get(3)?;
        let output_json: String = row.get(4)?;
        let created_at: i64 = row.get(5)?;
        let output: Value = serde_json::from_str(&output_json)
            .map_err(|err| CoreError::Storage(format!("review report corrupt: {err}")))?;
        let computed = hash::digest_value(&output)
            .map_err(|err| CoreError::Storage(format!("review report digest: {err}")))?;
        if computed != stored_digest {
            return Err(CoreError::Storage(format!(
                "review report {report_id} output digest does not match its record"
            )));
        }
        let (identity_digest, expected_id) = review_report_identity(
            &base_snapshot_id,
            candidate_snapshot_id.as_deref(),
            &mode,
            &output,
        )?;
        if expected_id != report_id {
            return Err(CoreError::Storage(format!(
                "review report {report_id} identity does not match its stored columns and output"
            )));
        }
        Ok(Some(serde_json::json!({
            "report_id": report_id,
            "identity_digest": identity_digest,
            "base_snapshot_id": base_snapshot_id,
            "candidate_snapshot_id": candidate_snapshot_id,
            "mode": mode,
            "output_digest": stored_digest,
            "created_at": created_at,
            "size_bytes": output_json.len(),
            "output": output,
        })))
    }

    pub fn list_review_reports(&self, project_id: &str) -> Result<Vec<Value>> {
        validate::require_id("project_id", project_id)?;
        let mut pins_statement = self.conn.prepare(
            "SELECT pin_id FROM retention_pins WHERE project_id=?1 ORDER BY pin_id",
        )?;
        let pins: Vec<String> = pins_statement
            .query_map((project_id,), |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut statement = self.conn.prepare(
            "SELECT report_id,base_snapshot_id,candidate_snapshot_id,mode,output_digest,created_at,length(output_json)
             FROM review_reports WHERE project_id=?1 ORDER BY created_at DESC, report_id DESC",
        )?;
        let rows = statement.query_map((project_id,), |row| {
            let report_id: String = row.get(0)?;
            let prefix = format!("{report_id}.");
            let report_pins: Vec<&String> = pins
                .iter()
                .filter(|pin| pin.starts_with(&prefix))
                .collect();
            Ok(serde_json::json!({
                "report_id": report_id,
                "base_snapshot_id": row.get::<_, String>(1)?,
                "candidate_snapshot_id": row.get::<_, Option<String>>(2)?,
                "mode": row.get::<_, String>(3)?,
                "output_digest": row.get::<_, String>(4)?,
                "created_at": row.get::<_, i64>(5)?,
                "size_bytes": row.get::<_, i64>(6)?,
                "retention": {
                    "state": if report_pins.is_empty() { "unpinned" } else { "pinned" },
                    "pin_ids": report_pins,
                    "reason": if report_pins.is_empty() {
                        "no retention pins; snapshot/object reclaim is not blocked by this report"
                    } else {
                        "review report pins keep its snapshot citations readable"
                    },
                },
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Remove a persisted review report together with the pins it created.
    /// Removing only the row would leave orphan pins that silently block GC.
    /// Freeze pins are shared by content digest, so they are removed only when
    /// no remaining report still cites the frozen bytes.
    pub fn delete_review_report(&mut self, project_id: &str, report_id: &str) -> Result<Value> {
        validate::require_id("project_id", project_id)?;
        validate::require_id("report_id", report_id)?;
        let output_json: Option<String> = self
            .conn
            .query_row(
                "SELECT output_json FROM review_reports WHERE project_id=?1 AND report_id=?2",
                (project_id, report_id),
                |row| row.get(0),
            )
            .ok();
        let freeze_pins: Vec<(String, String)> = output_json
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .map(|output| {
                let mut digests = std::collections::BTreeSet::new();
                collect_blob_digests(&output, &mut digests);
                digests
                    .into_iter()
                    .map(|digest| (freeze_pin_id(&digest), digest))
                    .collect()
            })
            .unwrap_or_default();
        let tx = self.conn.unchecked_transaction()?;
        let pins_removed = tx.execute(
            "DELETE FROM retention_pins WHERE project_id=?1 AND pin_id LIKE ?2",
            (project_id, format!("{report_id}.%")),
        )?;
        let removed = tx.execute(
            "DELETE FROM review_reports WHERE project_id=?1 AND report_id=?2",
            (project_id, report_id),
        )?;
        let mut freeze_pins_removed = 0usize;
        for (pin_id, digest) in freeze_pins {
            let still_cited: i64 = tx.query_row(
                "SELECT COUNT(*) FROM review_reports WHERE project_id=?1 AND instr(output_json,?2)>0",
                (project_id, &digest),
                |row| row.get(0),
            )?;
            if still_cited == 0 {
                freeze_pins_removed += tx.execute(
                    "DELETE FROM retention_pins WHERE project_id=?1 AND pin_id=?2",
                    (project_id, &pin_id),
                )?;
            }
        }
        tx.commit()?;
        Ok(serde_json::json!({
            "report_id": report_id,
            "removed": removed == 1,
            "pins_removed": pins_removed + freeze_pins_removed,
            "freeze_pins_removed": freeze_pins_removed,
        }))
    }

    pub(crate) fn next_event_sequence(&self, project_id: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(sequence)+1, 0) FROM events WHERE project_id=?1",
            (project_id,),
            |row| row.get(0),
        )?)
    }
}

/// Content identity of a snapshot: the manifest without `id` and `created_at`
/// (S19 §1). Re-capturing identical bytes keeps the same identity even though
/// the timestamp changes.
fn snapshot_identity(value: &serde_json::Value) -> Result<String> {
    let mut identity = value.clone();
    if let Some(object) = identity.as_object_mut() {
        object.remove("id");
        object.remove("created_at");
    }
    hash::canonical_json(&identity)
        .map_err(|err| CoreError::invalid(format!("snapshot identity: {err}")))
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    const MIGRATIONS: &[(i64, &str)] = &[
        (1, include_str!("migrations/0001_init.sql")),
        (2, include_str!("migrations/0002_jobs_events.sql")),
        (3, include_str!("migrations/0003_event_retention.sql")),
        (4, include_str!("migrations/0004_project_lifecycle.sql")),
        (5, include_str!("migrations/0005_workspace_handles.sql")),
        (6, include_str!("migrations/0006_runtime.sql")),
        (7, include_str!("migrations/0007_scenarios.sql")),
        (8, include_str!("migrations/0008_runtime_causal.sql")),
        (9, include_str!("migrations/0009_interpretation.sql")),
        (10, include_str!("migrations/0010_plans.sql")),
        (11, include_str!("migrations/0011_changesets.sql")),
        (12, include_str!("migrations/0012_apply_journal.sql")),
        (13, include_str!("migrations/0013_verification.sql")),
        (14, include_str!("migrations/0014_instigator.sql")),
        (15, include_str!("migrations/0015_drift_backup.sql")),
        (16, include_str!("migrations/0016_retention.sql")),
        (17, include_str!("migrations/0017_runtime_metrics.sql")),
        (18, include_str!("migrations/0018_scenario_trace_link.sql")),
    ];

    #[test]
    fn a_version_18_ledger_upgrades_to_current() {
        let dir = std::env::temp_dir().join(format!(
            "archmeld-schema-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.sqlite3");
        {
            let conn = Connection::open(&db).unwrap();
            for (version, sql) in MIGRATIONS {
                conn.execute_batch(sql).unwrap();
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 0)",
                    (version,),
                )
                .unwrap();
                conn.pragma_update(None, "user_version", *version)
                    .unwrap();
            }
        }
        let store = Store::open(&dir).unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert!(store.table_exists("review_reports").unwrap());
        assert!(store.table_exists("storage_runs").unwrap());
        assert!(store.table_exists("access_audit_retention").unwrap());
        assert!(store.table_exists("runtime_metric_chunks").unwrap());
        assert!(store.table_exists("runtime_span_chunks").unwrap());
        assert!(store.table_exists("runtime_link_chunks").unwrap());
        assert!(store.table_exists("snapshot_graphs").unwrap());
        assert!(store.table_exists("working_copies").unwrap());
        assert!(store.table_exists("storage_policy").unwrap());
        let columns = |table: &str| -> Vec<String> {
            store
                .conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap()
                .query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .filter_map(|row| row.ok())
                .collect()
        };
        for column in ["expires_source", "policy_exception", "renewed_from"] {
            assert!(columns("execution_grants").iter().any(|item| item == column));
        }
        for column in ["grant_id", "state", "cancel_requested_at"] {
            assert!(columns("scenario_runs").iter().any(|item| item == column));
        }
        for column in ["grant_id", "cancel_requested_at"] {
            assert!(columns("verification_runs").iter().any(|item| item == column));
        }
        for dropped in ["entities_by_kind", "entities_by_role", "relations_by_kind"] {
            let exists: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                    (dropped,),
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(exists, 0, "{dropped} should be dropped by migration 26");
        }
        let entity_columns: Vec<String> = store
            .conn
            .prepare("PRAGMA table_info(entities)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .filter_map(|row| row.ok())
            .collect();
        assert!(entity_columns.iter().any(|column| column == "role"));
        let relation_columns: Vec<String> = store
            .conn
            .prepare("PRAGMA table_info(relations)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .filter_map(|row| row.ok())
            .collect();
        for column in ["call_site_line", "producer_resolution", "occurrence_count"] {
            assert!(relation_columns.iter().any(|item| item == column));
        }
        let file_columns: Vec<String> = store
            .conn
            .prepare("PRAGMA table_info(files)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .filter_map(|row| row.ok())
            .collect();
        assert!(file_columns.iter().any(|column| column == "git_blob"));
        assert!(store.table_exists("index_runs").unwrap_or(false));
        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    fn report_fixture() -> (tempfile::TempDir, Store, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        store.ensure_project("project.report", "expedition").unwrap();
        let base = format!("sha256:{}", "a".repeat(64));
        (dir, store, base)
    }

    #[test]
    fn review_report_rejects_oversized_output_before_writing() {
        let (_dir, mut store, base) = report_fixture();
        let output = serde_json::json!({"state": "clean", "payload": "x".repeat(MAX_REVIEW_REPORT_BYTES)});
        let error = store
            .insert_review_report("project.report", &base, None, "workspace", &output, &[])
            .unwrap_err();
        assert!(
            error.to_string().contains("limit"),
            "unexpected error: {error}"
        );
        let count: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM review_reports", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0, "an oversized report must not be half-written");
    }

    #[test]
    fn review_report_pin_failure_rolls_back_the_report() {
        let (_dir, mut store, base) = report_fixture();
        let output = serde_json::json!({"state": "clean"});
        let error = store
            .insert_review_report(
                "project.report",
                &base,
                None,
                "workspace",
                &output,
                &[("base".to_string(), String::new())],
            )
            .unwrap_err();
        assert!(!error.to_string().is_empty());
        let reports: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM review_reports", [], |row| row.get(0))
            .unwrap();
        let pins: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM retention_pins", [], |row| row.get(0))
            .unwrap();
        assert_eq!(reports, 0, "a failed pin must roll the report back");
        assert_eq!(pins, 0);
    }

    #[test]
    fn review_report_read_detects_column_and_output_tampering() {
        let (_dir, mut store, base) = report_fixture();
        let output = serde_json::json!({"state": "clean", "base_snapshot_id": base});
        let stored = store
            .insert_review_report(
                "project.report",
                &base,
                None,
                "workspace",
                &output,
                &[("base".to_string(), base.clone())],
            )
            .unwrap();
        let report_id = stored["report_id"].as_str().unwrap().to_string();

        // Identity covers base/candidate/mode and the output: renaming the row
        // without changing the content must be detected.
        let forged_id = "review.00000000000000000000000000000000";
        store
            .conn
            .execute(
                "UPDATE review_reports SET report_id=?1 WHERE report_id=?2",
                (forged_id, &report_id),
            )
            .unwrap();
        assert!(
            store.get_review_report("project.report", forged_id).is_err(),
            "identity mismatch must not be returned as a valid report"
        );

        // Restore the id, then tamper with the stored output.
        store
            .conn
            .execute(
                "UPDATE review_reports SET report_id=?1 WHERE report_id=?2",
                (&report_id, forged_id),
            )
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE review_reports SET output_json=?1 WHERE report_id=?2",
                (r#"{"state":"changed"}"#, &report_id),
            )
            .unwrap();
        assert!(
            store.get_review_report("project.report", &report_id).is_err(),
            "output digest mismatch must be reported as corruption"
        );
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn storage_stats_exposes_pages_wal_and_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state")).unwrap();
        let stats = store.storage_stats().unwrap();
        assert_eq!(stats["journal_mode"], "wal");
        assert_eq!(stats["page_size"], 4096);
        assert_eq!(stats["auto_vacuum"], 2);
        assert!(stats["db_bytes"].as_u64().unwrap() > 0);
        assert!(
            stats["journal_size_limit"].as_i64().unwrap() >= 64 * 1024 * 1024,
            "{stats}"
        );
        store.checkpoint(true).unwrap();
    }
}
