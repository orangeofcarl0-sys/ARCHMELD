// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! `grant` CLI: issue, list and revoke stored execution grants.

use super::*;

#[derive(clap::Args)]
pub(crate) struct GrantArgs {
    #[command(subcommand)]
    pub(crate) action: GrantAction,
}

#[derive(clap::Subcommand)]
pub(crate) enum GrantAction {
    /// Issue a stored scenario or verification grant.
    Issue(GrantIssueArgs),
    /// List grants for one project or for the whole ledger.
    List(GrantListArgs),
    /// Revoke one grant.
    Revoke(GrantRevokeArgs),
}

#[derive(clap::Args)]
pub(crate) struct GrantIssueArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: String,
    /// `scenario` or `verification`.
    #[arg(long, value_parser = ["scenario", "verification"])]
    pub(crate) kind: String,
    /// Workspace root; the grant is bound to its derived `ws.` handle.
    #[arg(long)]
    pub(crate) workspace: PathBuf,
    /// Optional snapshot this grant is limited to.
    #[arg(long)]
    pub(crate) snapshot: Option<String>,
    #[arg(long)]
    pub(crate) reason: String,
    /// Unix seconds; omitted applies the kind default TTL.
    #[arg(long)]
    pub(crate) expires_at: Option<i64>,
    /// Relative lifetime such as 30m, 1h or 7d (mutually exclusive with --expires-at).
    #[arg(long)]
    pub(crate) expires_in: Option<String>,
    /// Explicitly request a grant without an expiry (admin override; requires --admin-override).
    #[arg(long)]
    pub(crate) no_expiry: bool,
    /// Acknowledge the local admin policy override for --no-expiry or expiry above the normal maximum.
    #[arg(long)]
    pub(crate) admin_override: bool,
    /// Issue this grant as a renewal of an existing grant with the same scope.
    #[arg(long)]
    pub(crate) renew_of: Option<String>,
    #[arg(long)]
    pub(crate) grant_id: Option<String>,
    /// Stable key; defaults to a grant-scoped value.
    #[arg(long)]
    pub(crate) idempotency_key: Option<String>,
}

#[derive(clap::Args)]
pub(crate) struct GrantListArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: Option<String>,
    #[arg(long, default_value_t = 100)]
    pub(crate) limit: usize,
}

#[derive(clap::Args)]
pub(crate) struct GrantRevokeArgs {
    #[arg(long)]
    pub(crate) state: PathBuf,
    #[arg(long)]
    pub(crate) project: String,
    #[arg(long)]
    pub(crate) grant_id: String,
}

pub(crate) fn run_grant_command(args: GrantArgs) -> Result<Value, String> {
    match args.action {
        GrantAction::Issue(args) => {
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            let workspace_handle =
                archmeld_core::manager::derived_workspace_handle(&args.workspace)
                    .map_err(|error| error.to_string())?;
            let idempotency_key = args.idempotency_key.unwrap_or_else(|| {
                format!(
                    "grant-{}-{}-{}",
                    args.project, args.kind, workspace_handle
                )
            });
            if args.no_expiry && (args.expires_at.is_some() || args.expires_in.is_some()) {
                return Err("--no-expiry cannot be combined with --expires-at or --expires-in".into());
            }
            if args.expires_at.is_some() && args.expires_in.is_some() {
                return Err("--expires-at and --expires-in cannot both be provided".into());
            }
            let expires_in_seconds = match args.expires_in.as_deref() {
                Some(text) => Some(parse_expires_in(text)?),
                None => None,
            };
            let request = json!({
                "project_id": args.project,
                "kind": args.kind,
                "workspace_handle": workspace_handle,
                "snapshot_id": args.snapshot,
                "reason": args.reason,
                "expires_at": args.expires_at,
                "expires_in_seconds": expires_in_seconds,
                "no_expiry": args.no_expiry,
                "renewed_from": args.renew_of,
                "grant_id": args.grant_id,
                "idempotency_key": idempotency_key,
            });
            let mut result = archmeld_core::grants::issue_grant_with_policy(
                &mut store,
                &request,
                "cli.local",
                args.admin_override,
            )
            .map_err(|error| error.to_string())?;
            result["command"] = json!("grant-issue");
            Ok(result)
        }
        GrantAction::List(args) => {
            let store = Store::open(&args.state).map_err(|error| error.to_string())?;
            let mut result = archmeld_core::grants::list_grants(
                &store,
                args.project.as_deref(),
                args.limit,
            )
            .map_err(|error| error.to_string())?;
            result["command"] = json!("grant-list");
            Ok(result)
        }
        GrantAction::Revoke(args) => {
            let mut store = Store::open(&args.state).map_err(|error| error.to_string())?;
            let mut result =
                archmeld_core::grants::revoke_grant(&mut store, &args.project, &args.grant_id, "cli.local")
                    .map_err(|error| error.to_string())?;
            result["command"] = json!("grant-revoke");
            Ok(result)
        }
    }
}

fn parse_expires_in(text: &str) -> Result<i64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("--expires-in must not be empty".to_string());
    }
    let (number, multiplier) = match text.chars().last().unwrap_or('s') {
        's' => (&text[..text.len() - 1], 1i64),
        'm' => (&text[..text.len() - 1], 60),
        'h' => (&text[..text.len() - 1], 60 * 60),
        'd' => (&text[..text.len() - 1], 24 * 60 * 60),
        _ => (text, 1),
    };
    let value: i64 = number
        .parse()
        .map_err(|_| format!("invalid --expires-in {text:?}; use e.g. 30m, 1h or 7d"))?;
    if value <= 0 {
        return Err("--expires-in must be positive".to_string());
    }
    value
        .checked_mul(multiplier)
        .filter(|seconds| *seconds > 0)
        .ok_or_else(|| format!("--expires-in {text:?} overflows seconds"))
}
