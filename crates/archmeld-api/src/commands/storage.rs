// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Read-only storage report, explicit WAL/VACUUM maintenance, CAS GC and
//! opt-in retention.

use archmeld_core::retention::{configure_retention, retention_status};
use archmeld_core::storage::{
    compact_storage, duration_seconds, gc_storage, prune_storage, require_existing_state,
    storage_status, MaintenanceLock,
};
use archmeld_core::storage_policy::{maintain_storage, policy_report, update_policy};
use archmeld_core::store::Store;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(clap::Args)]
pub(crate) struct StorageArgs {
    #[command(subcommand)]
    pub(crate) action: StorageAction,
}

#[derive(clap::Subcommand)]
pub(crate) enum StorageAction {
    /// Report SQLite page/WAL/CAS sizes without changing the ledger.
    Status(StorageStatusArgs),
    /// Checkpoint the WAL and VACUUM only when the freelist exceeds 20%.
    Compact(StorageCompactArgs),
    /// Mark-and-sweep unreferenced CAS objects; dry-run unless --apply.
    Gc(StorageGcArgs),
    /// Prune aged runtime, index-run, audit, job, idempotency and event rows.
    Prune(StoragePruneArgs),
    /// Show or configure snapshot retention (default keep 10, automatic).
    Retention(StorageRetentionArgs),
    /// Show or configure lifecycle policy (TTLs, cache and state budgets).
    Policy(StoragePolicyArgs),
    /// Expire working copies, audit exports, over-budget caches, then GC.
    Maintain(StorageMaintainArgs),
}

#[derive(clap::Args)]
pub(crate) struct StorageStatusArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
}

#[derive(clap::Args)]
pub(crate) struct StorageCompactArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    /// Actually VACUUM; without this flag the command is a dry-run.
    #[arg(long)]
    pub(crate) apply: bool,
}

#[derive(clap::Args)]
pub(crate) struct StorageGcArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    /// Keep unreferenced objects/temp files younger than this many hours.
    #[arg(long, default_value_t = 24)]
    pub(crate) older_than_hours: i64,
    /// Actually delete rows and CAS files; without this flag it is a dry-run.
    #[arg(long)]
    pub(crate) apply: bool,
}

#[derive(clap::Args)]
pub(crate) struct StorageRetentionArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: String,
    /// Keep only this many newest snapshots (1..=100000).
    #[arg(long)]
    pub(crate) keep_snapshots: Option<i64>,
    /// Enable/disable capture-time automatic pruning (true or false).
    #[arg(long, action = clap::ArgAction::Set, value_name = "BOOL")]
    pub(crate) auto_prune: Option<bool>,
    /// Persist a changed policy; without this flag only report or preview it.
    #[arg(long)]
    pub(crate) apply: bool,
}

#[derive(clap::Args)]
pub(crate) struct StoragePolicyArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: Option<String>,
    /// Policy assignments in key=value form (repeatable).
    #[arg(long = "set")]
    pub(crate) set: Vec<String>,
    /// Persist the policy; without this flag the command only reports or previews.
    #[arg(long)]
    pub(crate) apply: bool,
}

#[derive(clap::Args)]
pub(crate) struct StorageMaintainArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: Option<String>,
    /// Grace window for unreferenced CAS objects; zero inspects all orphans.
    #[arg(long, default_value_t = 24)]
    pub(crate) older_than_hours: i64,
    /// Actually delete; without this flag the command is a dry-run.
    #[arg(long)]
    pub(crate) apply: bool,
}

#[derive(clap::Args)]
pub(crate) struct StoragePruneArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: String,
    /// Keep only this many newest snapshots (reference-guarded).
    #[arg(long)]
    pub(crate) snapshots_keep: Option<i64>,
    /// Delete rebuildable helper parse caches (index-graph and codegraph).
    #[arg(long)]
    pub(crate) clear_index_cache: bool,
    /// Delete runtime runs older than this many days.
    #[arg(long)]
    pub(crate) runtime_days: Option<i64>,
    /// Delete non-latest index-run rows older than this many days.
    #[arg(long)]
    pub(crate) index_runs_days: Option<i64>,
    /// Export and delete access-audit rows older than this many days.
    #[arg(long)]
    pub(crate) audit_days: Option<i64>,
    /// Delete terminal jobs older than this many days.
    #[arg(long)]
    pub(crate) jobs_days: Option<i64>,
    /// Delete idempotency rows older than this many days.
    #[arg(long)]
    pub(crate) idempotency_days: Option<i64>,
    /// Delete events below this sequence and advance the resync watermark.
    #[arg(long)]
    pub(crate) events_before_sequence: Option<i64>,
    /// Actually delete; without this flag the command is a dry-run.
    #[arg(long)]
    pub(crate) apply: bool,
}

pub(crate) fn run_storage_command(args: StorageArgs) -> Result<Value, String> {
    match args.action {
        StorageAction::Status(args) => {
            let store = Store::open(&args.state).map_err(|error| error.to_string())?;
            storage_status(&store).map_err(|error| error.to_string())
        }
        StorageAction::Compact(args) => {
            if !args.apply {
                let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
                return compact_storage(&mut store, true).map_err(|error| error.to_string());
            }
            require_existing_state(&args.state).map_err(|error| error.to_string())?;
            let _lock =
                MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?;
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            compact_storage(&mut store, false).map_err(|error| error.to_string())
        }
        StorageAction::Gc(args) => {
            if args.apply {
                require_existing_state(&args.state).map_err(|error| error.to_string())?;
            }
            let _lock = if args.apply {
                Some(MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let grace = duration_seconds(args.older_than_hours, 3_600)
                .map_err(|error| error.to_string())?;
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            gc_storage(&mut store, !args.apply, grace).map_err(|error| error.to_string())
        }
        StorageAction::Retention(args) => {
            let mutating = args.keep_snapshots.is_some() || args.auto_prune.is_some();
            if args.apply && mutating {
                require_existing_state(&args.state).map_err(|error| error.to_string())?;
            }
            let _lock = if args.apply && mutating {
                Some(MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            let current = retention_status(&store, &args.project).map_err(|error| error.to_string())?;
            if !mutating {
                return Ok(current);
            }
            let keep = args.keep_snapshots.unwrap_or_else(|| {
                current["effective_keep_snapshots"]
                    .as_i64()
                    .unwrap_or(archmeld_core::retention::DEFAULT_KEEP_SNAPSHOTS)
            });
            let auto = args.auto_prune.unwrap_or_else(|| {
                current["effective_auto_prune"]
                    .as_bool()
                    .unwrap_or(archmeld_core::retention::DEFAULT_AUTO_PRUNE)
            });
            if !args.apply {
                return Ok(json!({
                    "dry_run": true,
                    "project_id": args.project,
                    "configured": current["configured"],
                    "keep_snapshots": keep,
                    "auto_prune": auto,
                    "policy_source": current["policy_source"],
                    "current": current,
                    "note": "run with --apply to persist this retention policy",
                }));
            }
            let request = json!({
                "project_id": args.project,
                "keep_snapshots": keep,
                "auto_prune": auto,
            });
            configure_retention(&mut store, &request).map_err(|error| error.to_string())
        }
        StorageAction::Policy(args) => {
            if args.apply && !args.set.is_empty() {
                require_existing_state(&args.state).map_err(|error| error.to_string())?;
            }
            let _lock = if args.apply && !args.set.is_empty() {
                Some(MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            if args.set.is_empty() {
                return policy_report(&store, args.project.as_deref())
                    .map_err(|error| error.to_string());
            }
            let mut updates = Vec::new();
            for assignment in &args.set {
                let Some((key, raw)) = assignment.split_once('=') else {
                    return Err(format!("--set expects key=value, got {assignment}"));
                };
                let value = serde_json::from_str(raw).unwrap_or_else(|_| json!(raw));
                updates.push((key.to_string(), value));
            }
            update_policy(&mut store, args.project.as_deref(), &updates, !args.apply)
                .map_err(|error| error.to_string())
        }
        StorageAction::Maintain(args) => {
            if args.apply {
                require_existing_state(&args.state).map_err(|error| error.to_string())?;
            }
            let _lock = if args.apply {
                Some(MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            let request = json!({
                "project_id": args.project,
                "older_than_hours": args.older_than_hours,
            });
            maintain_storage(&mut store, &request, !args.apply)
                .map_err(|error| error.to_string())
        }
        StorageAction::Prune(args) => {
            if args.apply {
                require_existing_state(&args.state).map_err(|error| error.to_string())?;
            }
            let request = json!({
                "project_id": args.project,
                "snapshots_keep": args.snapshots_keep,
                "clear_index_cache": args.clear_index_cache,
                "runtime_days": args.runtime_days,
                "index_runs_days": args.index_runs_days,
                "audit_days": args.audit_days,
                "jobs_days": args.jobs_days,
                "idempotency_days": args.idempotency_days,
                "events_before_sequence": args.events_before_sequence,
            });
            let _lock = if args.apply {
                Some(MaintenanceLock::acquire(&args.state).map_err(|error| error.to_string())?)
            } else {
                None
            };
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            prune_storage(&mut store, &request, !args.apply)
                .map_err(|error| error.to_string())
        }
    }
}
