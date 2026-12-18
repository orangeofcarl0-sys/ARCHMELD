// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Storage helpers for run-to-grant binding and cross-process cancellation.

use super::Store;
use crate::error::{CoreError, Result};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveGrantRun {
    pub kind: String,
    pub run_id: String,
    pub state: String,
    pub cancel_requested_at: Option<i64>,
}

impl ActiveGrantRun {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "kind": self.kind,
            "run_id": self.run_id,
            "state": self.state,
            "cancel_requested_at": self.cancel_requested_at,
        })
    }
}

pub struct VerificationRunStart<'a> {
    pub project_id: &'a str,
    pub verification_id: &'a str,
    pub changeset_id: &'a str,
    pub changeset_revision: i64,
    pub snapshot_id: &'a str,
    pub base_snapshot_id: &'a str,
    pub contract_id: &'a str,
    pub contract_digest: &'a str,
    pub toolchain_digest: &'a str,
    pub environment_json: &'a str,
    pub started_at: i64,
    pub grant_id: &'a str,
}

impl Store {
    pub fn start_verification_run(&mut self, run: &VerificationRunStart<'_>) -> Result<()> {
        let changed = self.conn.execute(
            "INSERT INTO verification_runs
             (project_id,verification_id,changeset_id,changeset_revision,snapshot_id,
              base_snapshot_id,contract_id,contract_digest,toolchain_digest,environment_json,
              state,verdict_json,started_at,finished_at,created_at,grant_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'running','{}',?11,NULL,?11,?12)",
            (
                run.project_id,
                run.verification_id,
                run.changeset_id,
                run.changeset_revision,
                run.snapshot_id,
                run.base_snapshot_id,
                run.contract_id,
                run.contract_digest,
                run.toolchain_digest,
                run.environment_json,
                run.started_at,
                run.grant_id,
            ),
        )?;
        if changed != 1 {
            return Err(CoreError::Storage(format!(
                "verification run {} could not be registered",
                run.verification_id
            )));
        }
        Ok(())
    }

    pub fn start_scenario_run(
        &mut self,
        project_id: &str,
        run_id: &str,
        snapshot_id: &str,
        config_digest: &str,
        grant_id: &str,
        now: i64,
    ) -> Result<()> {
        let changed = self.conn.execute(
            "INSERT INTO scenario_runs
             (project_id,run_id,snapshot_id,config_digest,manifest_json,exit_code,timed_out,
              stdout_digest,stderr_digest,created_at,grant_id,state,cancel_requested_at)
             VALUES (?1,?2,?3,?4,'{}',NULL,0,NULL,NULL,?5,?6,'running',NULL)",
            (project_id, run_id, snapshot_id, config_digest, now, grant_id),
        )?;
        if changed != 1 {
            return Err(CoreError::Storage(format!(
                "scenario run {run_id} could not be registered"
            )));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish_scenario_run(
        &mut self,
        project_id: &str,
        run_id: &str,
        manifest_json: &str,
        exit_code: Option<i32>,
        timed_out: bool,
        stdout_digest: &str,
        stderr_digest: &str,
        state: &str,
    ) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE scenario_runs
             SET manifest_json=?1, exit_code=?2, timed_out=?3, stdout_digest=?4,
                 stderr_digest=?5, state=?6
             WHERE project_id=?7 AND run_id=?8",
            (
                manifest_json,
                exit_code,
                if timed_out { 1 } else { 0 },
                stdout_digest,
                stderr_digest,
                state,
                project_id,
                run_id,
            ),
        )?;
        if changed != 1 {
            return Err(CoreError::Storage(format!(
                "scenario run {run_id} was not registered before finalize"
            )));
        }
        Ok(())
    }

    pub fn abort_scenario_run(&mut self, project_id: &str, run_id: &str, state: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE scenario_runs SET state=?3
             WHERE project_id=?1 AND run_id=?2 AND state IN ('running','cancel_requested')",
            (project_id, run_id, state),
        )?;
        Ok(())
    }

    /// Remove a row registered during prepare when preparation failed before
    /// any command ran, so the same run id can be retried cleanly.
    pub fn discard_prepared_scenario_run(&mut self, project_id: &str, run_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM scenario_runs
             WHERE project_id=?1 AND run_id=?2 AND state='failed'
               AND manifest_json='{}' AND exit_code IS NULL",
            (project_id, run_id),
        )?;
        Ok(())
    }

    /// Record a cancellation request for one registered scenario run. Returns
    /// true when the run exists and is active (or already cancel-requested).
    pub fn cancel_scenario_run(&mut self, project_id: &str, run_id: &str, now: i64) -> Result<bool> {
        let active: Option<String> = self
            .conn
            .query_row(
                "SELECT state FROM scenario_runs WHERE project_id=?1 AND run_id=?2",
                (project_id, run_id),
                |row| row.get(0),
            )
            .ok();
        let Some(state) = active else {
            return Ok(false);
        };
        if state != "running" && state != "cancel_requested" {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE scenario_runs
             SET state='cancel_requested', cancel_requested_at=COALESCE(cancel_requested_at, ?3)
             WHERE project_id=?1 AND run_id=?2
               AND state IN ('running','cancel_requested')",
            (project_id, run_id, now),
        )?;
        Ok(true)
    }

    pub fn request_verification_cancel(
        &mut self,
        project_id: &str,
        verification_id: &str,
        now: i64,
    ) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE verification_runs
             SET cancel_requested_at=COALESCE(cancel_requested_at, ?3)
             WHERE project_id=?1 AND verification_id=?2 AND state='running'",
            (project_id, verification_id, now),
        )?;
        Ok(changed > 0)
    }

    /// True when this run has a persistent cancellation request or its grant
    /// has been revoked. Used by runners in any process.
    pub fn run_cancel_requested(
        &self,
        project_id: &str,
        kind: &str,
        run_id: &str,
    ) -> Result<bool> {
        let sql = match kind {
            "scenario" => {
                "SELECT CASE WHEN r.cancel_requested_at IS NOT NULL OR g.revoked_at IS NOT NULL
                              THEN 1 ELSE 0 END
                 FROM scenario_runs r
                 LEFT JOIN execution_grants g
                   ON g.project_id=r.project_id AND g.grant_id=r.grant_id
                 WHERE r.project_id=?1 AND r.run_id=?2"
            }
            "verification" => {
                "SELECT CASE WHEN r.cancel_requested_at IS NOT NULL OR g.revoked_at IS NOT NULL
                              THEN 1 ELSE 0 END
                 FROM verification_runs r
                 LEFT JOIN execution_grants g
                   ON g.project_id=r.project_id AND g.grant_id=r.grant_id
                 WHERE r.project_id=?1 AND r.verification_id=?2"
            }
            other => {
                return Err(CoreError::invalid(format!(
                    "unknown execution run kind {other}"
                )))
            }
        };
        let requested: i64 = self
            .conn
            .query_row(sql, (project_id, run_id), |row| row.get(0))
            .unwrap_or(0);
        Ok(requested != 0)
    }

    /// Mark active runs under one grant as cancel-requested in a single
    /// transaction, returning only the runs newly signalled by this call.
    pub fn mark_grant_runs_cancelled(
        &mut self,
        project_id: &str,
        grant_id: &str,
        now: i64,
    ) -> Result<Vec<ActiveGrantRun>> {
        let tx = self.conn.transaction()?;
        let mut affected = Vec::new();
        {
            let mut statement = tx.prepare(
                "SELECT run_id FROM scenario_runs
                 WHERE project_id=?1 AND grant_id=?2 AND state='running'
                   AND cancel_requested_at IS NULL
                 ORDER BY created_at, run_id",
            )?;
            let rows = statement.query_map((project_id, grant_id), |row| row.get::<_, String>(0))?;
            let ids: Vec<String> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            for run_id in ids {
                let changed = tx.execute(
                    "UPDATE scenario_runs
                     SET state='cancel_requested', cancel_requested_at=?3
                     WHERE project_id=?1 AND run_id=?2 AND state='running'
                       AND cancel_requested_at IS NULL",
                    (project_id, &run_id, now),
                )?;
                if changed > 0 {
                    affected.push(ActiveGrantRun {
                        kind: "scenario".to_string(),
                        run_id,
                        state: "cancel_requested".to_string(),
                        cancel_requested_at: Some(now),
                    });
                }
            }
        }
        {
            let mut statement = tx.prepare(
                "SELECT verification_id FROM verification_runs
                 WHERE project_id=?1 AND grant_id=?2 AND state='running'
                   AND cancel_requested_at IS NULL
                 ORDER BY created_at, verification_id",
            )?;
            let rows = statement.query_map((project_id, grant_id), |row| row.get::<_, String>(0))?;
            let ids: Vec<String> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            for verification_id in ids {
                let changed = tx.execute(
                    "UPDATE verification_runs SET cancel_requested_at=?3
                     WHERE project_id=?1 AND verification_id=?2 AND state='running'
                       AND cancel_requested_at IS NULL",
                    (project_id, &verification_id, now),
                )?;
                if changed > 0 {
                    affected.push(ActiveGrantRun {
                        kind: "verification".to_string(),
                        run_id: verification_id,
                        state: "cancel_requested".to_string(),
                        cancel_requested_at: Some(now),
                    });
                }
            }
        }
        tx.commit()?;
        Ok(affected)
    }
}
