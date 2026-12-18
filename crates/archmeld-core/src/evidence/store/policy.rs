// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! SQLite persistence for artifact lifecycle policy values.

use super::{now_unix, Store};
use crate::error::{CoreError, Result};
use serde_json::Value;
use std::collections::BTreeMap;

impl Store {
    pub fn storage_policy_values(&self, scope: &str) -> Result<BTreeMap<String, Value>> {
        let mut statement = self.conn.prepare(
            "SELECT key, value_json FROM storage_policy WHERE scope=?1 ORDER BY key",
        )?;
        let rows = statement.query_map((scope,), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut values = BTreeMap::new();
        for row in rows {
            let (key, raw) = row?;
            let value: Value = serde_json::from_str(&raw)
                .map_err(|error| CoreError::Storage(format!("storage policy {key} corrupt: {error}")))?;
            values.insert(key, value);
        }
        Ok(values)
    }

    pub fn set_storage_policy_value(
        &mut self,
        scope: &str,
        key: &str,
        value: &Value,
    ) -> Result<()> {
        let encoded = serde_json::to_string(value)
            .map_err(|error| CoreError::Storage(format!("storage policy encode: {error}")))?;
        self.conn.execute(
            "INSERT INTO storage_policy (scope, key, value_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scope, key) DO UPDATE SET
               value_json=excluded.value_json,
               updated_at=excluded.updated_at",
            (scope, key, &encoded, now_unix()),
        )?;
        Ok(())
    }

    pub fn storage_policy_scopes(&self) -> Result<Vec<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT DISTINCT scope FROM storage_policy ORDER BY scope")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }
}
