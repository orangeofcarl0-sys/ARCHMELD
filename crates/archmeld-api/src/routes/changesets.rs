// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! `changesets` HTTP handlers.

use crate::*;

pub(crate) async fn propose_contract_handler(
    State(state): State<ApiState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut store = lock_mut(&state)?;
    let contract = propose_contract(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(contract))
}

pub(crate) async fn get_contract_handler(
    State(state): State<ApiState>,
    Path(contract_id): Path<String>,
    Query(params): Query<ProjectQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "getContract")
    })?;
    let store = lock(&state)?;
    let contract = get_contract(&store, &project_id, &contract_id).map_err(ApiError::core_err)?;
    Ok(Json(contract))
}

pub(crate) async fn propose_plan_handler(
    State(state): State<ApiState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut store = lock_mut(&state)?;
    let plan = propose_plan(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(plan))
}

pub(crate) async fn get_plan_handler(
    State(state): State<ApiState>,
    Path(plan_id): Path<String>,
    Query(params): Query<ProjectQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params
        .project_id
        .ok_or_else(|| ApiError::core(CoreError::invalid("project_id is required"), "getPlan"))?;
    let store = lock(&state)?;
    let plan = get_plan(&store, &project_id, &plan_id).map_err(ApiError::core_err)?;
    Ok(Json(plan))
}

pub(crate) async fn approve_plan_handler(
    State(state): State<ApiState>,
    Path(plan_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let object = body.as_object().ok_or_else(|| {
        ApiError::core(CoreError::invalid("approval body must be an object"), "approvePlan")
    })?;
    let project_id = object["project_id"]
        .as_str()
        .ok_or_else(|| ApiError::core(CoreError::invalid("project_id is required"), "approvePlan"))?;
    let expected_revision = object["expected_revision"]
        .as_i64()
        .ok_or_else(|| {
            ApiError::core(CoreError::invalid("expected_revision is required"), "approvePlan")
        })?;
    let contract_digest = object["contract_digest"]
        .as_str()
        .ok_or_else(|| {
            ApiError::core(CoreError::invalid("contract_digest is required"), "approvePlan")
        })?;
    let actor = object["actor"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::core(CoreError::invalid("actor is required"), "approvePlan"))?;
    let idempotency_key = object["idempotency_key"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ApiError::core(CoreError::invalid("idempotency_key is required"), "approvePlan")
        })?;
    let mut store = lock_mut(&state)?;
    let plan = approve_plan(
        &mut store,
        project_id,
        &plan_id,
        expected_revision,
        contract_digest,
        actor,
        idempotency_key,
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(plan))
}

pub(crate) async fn create_changeset_handler(
    State(state): State<ApiState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut store = lock_mut(&state)?;
    let changeset = create_changeset(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn get_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Query(params): Query<ProjectQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "getChangeSet")
    })?;
    let store = lock(&state)?;
    let changeset = get_changeset(&store, &project_id, &changeset_id).map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

#[derive(Deserialize)]
pub(crate) struct ChangesetListQuery {
    project_id: Option<String>,
    state: Option<String>,
}

pub(crate) async fn list_changesets_handler(
    State(state): State<ApiState>,
    Query(params): Query<ChangesetListQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "listChangeSets")
    })?;
    let store = lock(&state)?;
    let changesets =
        list_changesets(&store, &project_id, params.state.as_deref()).map_err(ApiError::core_err)?;
    Ok(Json(json!({"changesets": changesets})))
}

#[derive(Deserialize)]
pub(crate) struct ChangesetDiffQuery {
    project_id: Option<String>,
    max_bytes: Option<u64>,
}

pub(crate) async fn changeset_diff_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Query(params): Query<ChangesetDiffQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "diffChangeSet")
    })?;
    let store = lock(&state)?;
    let diff = changeset_diff(
        &store,
        &project_id,
        &changeset_id,
        params.max_bytes.unwrap_or(65536),
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(diff))
}

pub(crate) async fn prepare_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let body = with_changeset_id(body, &changeset_id, "prepareChangeSet")?;
    let mut store = lock_mut(&state)?;
    let changeset = prepare_changeset(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn approve_changeset_handler(
    State(state): State<ApiState>,
    Extension(principal): Extension<authority::Principal>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let body = with_changeset_id(body, &changeset_id, "approveChangeSet")?;
    let mut store = lock_mut(&state)?;
    let approval = approve_prepared_change_with(&mut store, &body, Some(&principal.id))
        .map_err(ApiError::core_err)?;
    Ok(Json(approval))
}

pub(crate) async fn reject_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let object = body.as_object().ok_or_else(|| {
        ApiError::core(CoreError::invalid("reject body must be an object"), "rejectChangeSet")
    })?;
    let project_id = object["project_id"].as_str().ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "rejectChangeSet")
    })?;
    let expected_revision = object["expected_revision"].as_i64().ok_or_else(|| {
        ApiError::core(
            CoreError::invalid("expected_revision is required"),
            "rejectChangeSet",
        )
    })?;
    let actor = object["actor"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ApiError::core(CoreError::invalid("actor is required"), "rejectChangeSet")
        })?;
    let mut store = lock_mut(&state)?;
    let changeset = reject_changeset(
        &mut store,
        project_id,
        &changeset_id,
        expected_revision,
        actor,
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn apply_changeset_handler(
    State(state): State<ApiState>,
    Extension(principal): Extension<authority::Principal>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let body = with_changeset_id(body, &changeset_id, "applyChangeSet")?;
    authority::require_live_workspace(&state, &body)?;
    let mut store = lock_mut(&state)?;
    let changeset = apply_changeset_authorized(
        &mut store,
        &body,
        Some(&principal.id),
        state.authority.separation_enforced(),
        None,
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn recover_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let body = with_changeset_id(body, &changeset_id, "recoverChangeSet")?;
    authority::require_live_workspace(&state, &body)?;
    let mut store = lock_mut(&state)?;
    let changeset = recover_changeset(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn verify_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let mut body = with_changeset_id(body, &changeset_id, "verifyChangeSet")?;
    authority::require_live_workspace(&state, &body)?;
    let project_id = body["project_id"].as_str().unwrap_or_default().to_string();
    let handle = body["workspace_handle"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let grant_id = body["execution_grant"]["grant_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let snapshot_id = body["snapshot_id"].as_str().map(str::to_string);
    if project_id.is_empty() || handle.is_empty() || grant_id.is_empty() {
        return Err(ApiError::core(
            CoreError::invalid(
                "project_id, workspace_handle and execution_grant.grant_id are required",
            ),
            "verifyChangeSet",
        ));
    }
    let stored = {
        let store = lock(&state)?;
        archmeld_core::grants::check_grant(
            &store,
            &project_id,
            &grant_id,
            "verification",
            &handle,
            snapshot_id.as_deref(),
        )
        .map_err(ApiError::core_err)?
    };
    body["execution_grant"]["reason"] = json!(stored.reason);
    let start = {
        let mut store = lock_mut(&state)?;
        verify_changeset_prepare(&mut store, &body).map_err(ApiError::core_err)?
    };
    let mut run = match start {
        VerificationStart::Completed(result) => return Ok(Json(result)),
        VerificationStart::Ready(run) => run,
    };
    let verification_id = run.verification_id().to_string();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_key = (project_id.clone(), verification_id.clone());
    if let Ok(mut active) = state.verification_cancels.lock() {
        active.insert(cancel_key.clone(), cancel.clone());
    }
    let watcher = CancelWatcher::spawn(
        &state.state_dir,
        &project_id,
        "verification",
        &verification_id,
        cancel.clone(),
    );
    // Close the race with a revoke that landed between the preflight check and
    // inserting the running verification row.
    {
        let store = lock(&state)?;
        if archmeld_core::grants::check_grant(
            &store,
            &project_id,
            &stored.grant_id,
            "verification",
            &handle,
            snapshot_id.as_deref(),
        )
        .is_err()
        {
            cancel.store(true, Ordering::SeqCst);
        }
    }
    let result: Result<Value, ApiError> = async {
        if run.should_run_checks() {
            for index in 0..run.check_count() {
                if cancel.load(Ordering::SeqCst) {
                    run.record_cancelled_check(index, "grant revoked or cancel requested");
                    continue;
                }
                let prepared = {
                    let mut store = lock_mut(&state)?;
                    run.prepare_check(&mut store, index)
                        .map_err(ApiError::core_err)?
                };
                let cancel_exec = cancel.clone();
                let executed = tokio::task::spawn_blocking(move || {
                    execute_verification_check(prepared, Some(cancel_exec.as_ref()))
                })
                .await
                .map_err(|error| {
                    ApiError::core(
                        CoreError::Storage(format!("verification task join: {error}")),
                        "verifyChangeSet",
                    )
                })?;
                let mut store = lock_mut(&state)?;
                run.record_executed_check(&mut store, executed)
                    .map_err(ApiError::core_err)?;
            }
        }
        let mut store = lock_mut(&state)?;
        run.finish(&mut store).map_err(ApiError::core_err)
    }
    .await;
    watcher.stop();
    if let Ok(mut active) = state.verification_cancels.lock() {
        active.remove(&cancel_key);
    }
    result.map(Json)
}

pub(crate) async fn accept_changeset_handler(
    State(state): State<ApiState>,
    Path(changeset_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let body = with_changeset_id(body, &changeset_id, "acceptChangeSet")?;
    authority::require_live_workspace(&state, &body)?;
    let mut store = lock_mut(&state)?;
    let changeset = accept_changeset(&mut store, &body).map_err(ApiError::core_err)?;
    Ok(Json(changeset))
}

pub(crate) async fn get_verification_handler(
    State(state): State<ApiState>,
    Path(verification_id): Path<String>,
    Query(params): Query<ProjectQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "getVerification")
    })?;
    let store = lock(&state)?;
    let verification =
        get_verification(&store, &project_id, &verification_id).map_err(ApiError::core_err)?;
    Ok(Json(verification))
}

#[derive(Deserialize)]
pub(crate) struct VerificationListQuery {
    project_id: Option<String>,
    changeset_id: Option<String>,
}

pub(crate) async fn list_verifications_handler(
    State(state): State<ApiState>,
    Query(params): Query<VerificationListQuery>,
) -> Result<Json<Value>, ApiError> {
    let project_id = params.project_id.ok_or_else(|| {
        ApiError::core(CoreError::invalid("project_id is required"), "listVerifications")
    })?;
    let store = lock(&state)?;
    let verifications = list_verifications(
        &store,
        &project_id,
        params.changeset_id.as_deref(),
    )
    .map_err(ApiError::core_err)?;
    Ok(Json(json!({"verifications": verifications})))
}
fn with_changeset_id(
    mut body: Value,
    changeset_id: &str,
    operation: &str,
) -> Result<Value, ApiError> {
    let object = body.as_object_mut().ok_or_else(|| {
        ApiError::core(
            CoreError::invalid(format!("{operation} body must be an object")),
            operation,
        )
    })?;
    if let Some(declared) = object.get("changeset_id").and_then(Value::as_str) {
        if declared != changeset_id {
            return Err(ApiError::core(
                CoreError::invalid("changeset_id in the path and body disagree"),
                operation,
            ));
        }
    }
    object.insert("changeset_id".to_string(), json!(changeset_id));
    Ok(body)
}
