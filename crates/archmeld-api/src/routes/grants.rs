// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! `grants` HTTP handlers: stored scenario/verification execution authority.

use crate::*;

pub(crate) async fn issue_grant_handler(
    State(state): State<ApiState>,
    Extension(principal): Extension<authority::Principal>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut store = lock_mut(&state)?;
    let admin_override = principal.has(crate::authority::Capability::Admin);
    let grant = archmeld_core::grants::issue_grant_with_policy(
        &mut store,
        &body,
        &principal.name,
        admin_override,
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(grant))
}

#[derive(Deserialize)]
pub(crate) struct GrantListQuery {
    project_id: Option<String>,
    limit: Option<usize>,
}

pub(crate) async fn list_grants_handler(
    State(state): State<ApiState>,
    Query(query): Query<GrantListQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = lock(&state)?;
    let mut value = archmeld_core::grants::list_grants(
        &store,
        query.project_id.as_deref(),
        query.limit.unwrap_or(100),
    )
    .map_err(ApiError::core_err)?;
    value["command"] = json!("list-grants");
    Ok(Json(value))
}

pub(crate) async fn revoke_grant_handler(
    State(state): State<ApiState>,
    Extension(principal): Extension<authority::Principal>,
    Path(grant_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let project_id = body["project_id"].as_str().ok_or_else(|| {
        ApiError::core(
            CoreError::invalid("project_id is required"),
            "revokeExecutionGrant",
        )
    })?;
    let value = {
        let mut store = lock_mut(&state)?;
        archmeld_core::grants::revoke_grant(
            &mut store,
            project_id,
            &grant_id,
            &principal.name,
        )
        .map_err(ApiError::core_err)?
    };
    if let Some(runs) = value["affected_runs"].as_array() {
        for run in runs {
            let kind = run["kind"].as_str().unwrap_or_default();
            let run_id = run["run_id"].as_str().unwrap_or_default();
            let key = (project_id.to_string(), run_id.to_string());
            let flag = match kind {
                "scenario" => state
                    .scenario_cancels
                    .lock()
                    .ok()
                    .and_then(|active| active.get(&key).cloned()),
                "verification" => state
                    .verification_cancels
                    .lock()
                    .ok()
                    .and_then(|active| active.get(&key).cloned()),
                _ => None,
            };
            if let Some(flag) = flag {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }
    Ok(Json(value))
}
