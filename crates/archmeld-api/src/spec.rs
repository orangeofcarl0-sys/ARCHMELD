// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Clap surface: the public command names and their argument structs.

use super::commands::*;
use clap::{Parser, Subcommand};
use serde_json::Value;

#[derive(Parser)]
#[command(
    name = "archmeld",
    version = env!("CARGO_PKG_VERSION"),
    long_version = concat!(
        env!("CARGO_PKG_VERSION"),
        "+",
        env!("ARCHMELD_GIT_SHORT")
    ),
    about = "Offline code evidence CLI",
    after_help = "COMMAND GROUPS\n  \
        Read-only:          status, storage status, brief, map, review-diff, verify-report, numeric-check\n  \
        Ledger writes:      index, refresh, evidence, trace-import, ledger-migrate, review-report, report, watch, scenario, storage compact/gc/maintain/policy/prune/retention\n  \
        Workspace writes:   init, mcp, brief --write, review-diff --persist/--freeze\n  \
        Secrets:            backup, verify-backup, restore-backup, rotate-backup, retain-backup\n\n\
        EXIT CODES\n  \
        review-diff --exit-code, status --fail-on-stale, map check --exit-code:\n  \
        0 = no difference / fresh / ok, 1 = changed / stale / absent, 2 = the check could not run.\n  \
        Without one of those flags success exits 0 and an invalid map exits 1."
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Commands,
}

/// Declared in help-group order: read-only first, then ledger writes,
/// workspace writes and secret handling. The group boundary is also repeated
/// in `after_help` because clap has no per-subcommand heading.
#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Read-only: report projects, latest snapshots, counts, languages and
    /// optional workspace freshness without mutating source or history.
    Status(StatusArgs),
    /// Read-only by default: report ledger storage; `compact/gc/maintain/policy/
    /// prune/retention --apply` perform explicit WAL/VACUUM, CAS sweep, lifecycle
    /// maintenance, policy or retention configuration.
    Storage(StorageArgs),
    /// Read-only unless --persist/--freeze: review the current workspace
    /// against a frozen snapshot. Static only: no build, test or runtime
    /// command is executed.
    ReviewDiff(ReviewDiffArgs),
    /// Read-only: verify every file in an existing report bundle.
    VerifyReport(VerifyArgs),
    /// Read-only: evaluate a numeric_tolerance predicate against artifacts
    /// without creating a verification or accepting a ChangeSet.
    NumericCheck(NumericCheckArgs),
    /// Read-only unless --write: build a one-screen project or change brief
    /// from the current snapshot.
    Brief(BriefArgs),
    /// Read-only: validate or report a committed evidence-bound cognition map.
    Map(MapArgs),
    /// Writes ledger: index a workspace into a local evidence ledger.
    Index(IndexArgs),
    /// Writes ledger: index the current workspace as a new snapshot and report
    /// the exact diff from the previous snapshot. The old snapshot and evidence
    /// are retained.
    Refresh(RefreshArgs),
    /// Writes ledger: import human-attested structural relations
    /// (reads/writes/owns).
    Evidence(EvidenceArgs),
    /// Writes ledger; handles execution authority: issue, list or revoke a
    /// stored scenario/verification grant.
    Grant(GrantArgs),
    /// Writes ledger: import a native runtime trace into an existing snapshot.
    TraceImport(TraceImportArgs),
    /// Writes a new state directory: copy a complete ledger into it with
    /// integrity checks. Merging into an existing ledger is refused.
    LedgerMigrate(MigrateArgs),
    /// Writes ledger for delete; read-only for list: manage persisted review
    /// reports and their retention pins.
    ReviewReport(ReviewReportArgs),
    /// Writes an external bundle: export a checksummed offline report for one
    /// snapshot.
    Report(ReportArgs),
    /// Writes ledger while polling: poll a workspace for drift against a base
    /// snapshot.
    Watch(WatchArgs),
    /// Launches a process and writes ledger: run one scenario command against
    /// an existing snapshot.
    Scenario(ScenarioArgs),
    /// Writes the workspace and ledger: one-command onboarding that indexes the
    /// workspace, registers its root, renders MCP configuration and installs
    /// the agent rule block.
    Init(InitArgs),
    /// Launches a client process when installing; writes external client
    /// configuration: print or install the MCP server entry.
    Mcp(McpArgs),
    /// Handles secrets: create a passphrase-encrypted backup of the ledger and
    /// CAS objects.
    Backup(BackupArgs),
    /// Handles secrets: verify an encrypted backup bundle.
    VerifyBackup(VerifyBackupArgs),
    /// Handles secrets and writes a new state directory: restore an encrypted
    /// backup.
    RestoreBackup(RestoreBackupArgs),
    /// Handles secrets: re-encrypt an encrypted backup under a new passphrase.
    RotateBackup(RotateBackupArgs),
    /// Handles secrets and writes an external copy: copy a verified encrypted
    /// backup to a path-based retention target.
    RetainBackup(RetainBackupArgs),
}

/// Explicit CI exit contract selected by a check flag. Without a flag the CLI
/// keeps its historical behaviour: success is 0, an invalid map is 1, errors
/// are 1.
#[derive(Clone, Copy)]
pub(crate) enum CheckMode {
    ReviewDiff,
    Status,
    Map,
}

pub(crate) fn check_mode(command: &Commands) -> Option<CheckMode> {
    match command {
        Commands::ReviewDiff(args) if args.exit_code => Some(CheckMode::ReviewDiff),
        Commands::Status(args) if args.fail_on_stale => Some(CheckMode::Status),
        Commands::Map(args) => match &args.action {
            MapAction::Check(args) | MapAction::Status(args) if args.exit_code => {
                Some(CheckMode::Map)
            }
            _ => None,
        },
        _ => None,
    }
}

/// 0 = same / fresh / ok, 1 = changed / stale / absent, 2 = the check could
/// not run (handled by the caller for `Err`).
pub(crate) fn check_exit(mode: CheckMode, value: &Value) -> u8 {
    match mode {
        CheckMode::ReviewDiff => {
            // Reading a persisted report is not a comparison.
            if value["mode"] == "report" {
                return 0;
            }
            if value["state"] == "changed" {
                1
            } else {
                0
            }
        }
        CheckMode::Status => {
            let changed = value["projects"]
                .as_array()
                .map(|projects| {
                    projects
                        .iter()
                        .any(|project| project["freshness"]["state"] == "changed")
                })
                .unwrap_or(false);
            if changed {
                1
            } else {
                0
            }
        }
        CheckMode::Map => {
            if value["state"] == "ok" {
                0
            } else {
                1
            }
        }
    }
}

/// Exit code for a successful run: the check contract when a flag is present,
/// otherwise the historical "invalid map is 1" rule.
pub(crate) fn exit_code(check: Option<CheckMode>, value: &Value) -> u8 {
    match check {
        Some(mode) => check_exit(mode, value),
        None if value["state"] == "invalid" => 1,
        None => 0,
    }
}

/// In a check mode a command that cannot run exits 2; otherwise errors stay 1.
pub(crate) fn error_code(check: Option<CheckMode>) -> u8 {
    if check.is_some() {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod command_surface {
    use super::*;
    use clap::CommandFactory;

    fn names(command: &clap::Command) -> Vec<String> {
        let mut names: Vec<String> = command
            .get_subcommands()
            .map(|subcommand| subcommand.get_name().to_string())
            .filter(|name| name != "help")
            .collect();
        names.sort();
        names
    }

    fn child<'a>(command: &'a clap::Command, name: &str) -> &'a clap::Command {
        command
            .get_subcommands()
            .find(|subcommand| subcommand.get_name() == name)
            .unwrap_or_else(|| panic!("missing subcommand {name}"))
    }

    /// A module split must not add, rename or remove a command. The nested
    /// action enums are part of the same public surface, so they are pinned
    /// here as well.
    #[test]
    fn command_tree_is_stable_across_module_splits() {
        let command = Cli::command();
        assert_eq!(
            names(&command),
            vec![
                "backup",
                "brief",
                "evidence",
                "grant",
                "index",
                "init",
                "ledger-migrate",
                "map",
                "mcp",
                "numeric-check",
                "refresh",
                "report",
                "restore-backup",
                "retain-backup",
                "review-diff",
                "review-report",
                "rotate-backup",
                "scenario",
                "status",
                "storage",
                "trace-import",
                "verify-backup",
                "verify-report",
                "watch",
            ]
        );
        assert_eq!(names(child(&command, "evidence")), vec!["import-human"]);
        assert_eq!(
            names(child(&command, "grant")),
            vec!["issue", "list", "revoke"]
        );
        assert_eq!(
            names(child(&command, "storage")),
            vec!["compact", "gc", "maintain", "policy", "prune", "retention", "status"]
        );
        assert_eq!(
            names(child(&command, "map")),
            vec!["check", "maintain", "status"]
        );
        assert_eq!(names(child(&command, "mcp")), vec!["install"]);
        assert_eq!(
            names(child(&command, "review-report")),
            vec!["delete", "list"]
        );
    }

    #[test]
    fn help_states_the_command_groups_and_the_exit_contract() {
        let command = Cli::command();
        let help = command
            .get_after_help()
            .map(|text| text.to_string())
            .unwrap_or_default();
        for expected in [
            "COMMAND GROUPS",
            "Read-only:",
            "Ledger writes:",
            "Workspace writes:",
            "Secrets:",
            "EXIT CODES",
            "2 = the check could not run",
        ] {
            assert!(help.contains(expected), "missing {expected} in:\n{help}");
        }
    }

    #[test]
    fn review_diff_maps_clean_changed_and_report() {
        assert_eq!(
            check_exit(CheckMode::ReviewDiff, &serde_json::json!({"state": "clean"})),
            0
        );
        assert_eq!(
            check_exit(
                CheckMode::ReviewDiff,
                &serde_json::json!({"state": "unchanged"})
            ),
            0
        );
        assert_eq!(
            check_exit(
                CheckMode::ReviewDiff,
                &serde_json::json!({"state": "changed"})
            ),
            1
        );
        assert_eq!(
            check_exit(
                CheckMode::ReviewDiff,
                &serde_json::json!({"state": "changed", "mode": "report"})
            ),
            0
        );
    }

    #[test]
    fn status_fails_only_on_changed_freshness() {
        assert_eq!(
            check_exit(
                CheckMode::Status,
                &serde_json::json!({"projects": [{"freshness": {"state": "clean"}}]})
            ),
            0
        );
        assert_eq!(
            check_exit(
                CheckMode::Status,
                &serde_json::json!({"projects": [{"freshness": {"state": "unknown"}}]})
            ),
            0
        );
        assert_eq!(
            check_exit(
                CheckMode::Status,
                &serde_json::json!({"projects": [
                    {"freshness": {"state": "clean"}},
                    {"freshness": {"state": "changed"}}
                ]})
            ),
            1
        );
    }

    #[test]
    fn map_fails_for_every_non_ok_state() {
        assert_eq!(check_exit(CheckMode::Map, &serde_json::json!({"state": "ok"})), 0);
        for state in ["absent", "needs_snapshot", "stale", "invalid"] {
            assert_eq!(
                check_exit(CheckMode::Map, &serde_json::json!({"state": state})),
                1,
                "{state}"
            );
        }
    }
}
