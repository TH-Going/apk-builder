use crate::error::{AppError, AppResult};
use crate::models::build::{
    BuildHistoryItem, BuildLogsPage, BuildStatusSnapshot, DeleteHistoryResult, PreflightReport,
};
use crate::services::build_orchestrator;
use crate::state::AppState;
use crate::utils::process::reveal_in_explorer;
use tauri::State;

#[tauri::command]
pub async fn build_preflight_check(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<PreflightReport> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || build_orchestrator::preflight_check(&st, &project_id))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn build_start(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<BuildStatusSnapshot> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || build_orchestrator::start_build(&st, &project_id))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn build_cancel(
    state: State<'_, AppState>,
    build_id: Option<String>,
) -> AppResult<()> {
    build_orchestrator::cancel_build(&state, build_id.as_deref()).await
}

#[tauri::command]
pub fn build_get_status(
    state: State<'_, AppState>,
    build_id: Option<String>,
) -> AppResult<Option<BuildStatusSnapshot>> {
    build_orchestrator::get_build_status(&state, build_id.as_deref())
}

#[tauri::command]
pub fn build_list_snapshots(
    state: State<'_, AppState>,
) -> AppResult<Vec<BuildStatusSnapshot>> {
    build_orchestrator::list_build_snapshots(&state)
}

#[tauri::command]
pub fn build_read_logs(
    state: State<'_, AppState>,
    build_id: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    level: Option<String>,
) -> AppResult<BuildLogsPage> {
    build_orchestrator::read_build_logs(
        &state,
        build_id.as_deref(),
        offset.unwrap_or(0),
        limit.unwrap_or(200),
        level.as_deref(),
    )
}

#[tauri::command]
pub async fn build_get_history(
    state: State<'_, AppState>,
    project_id: Option<String>,
) -> AppResult<Vec<BuildHistoryItem>> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || build_orchestrator::get_history(&st, project_id.as_deref()))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn build_delete_history(
    state: State<'_, AppState>,
    ids: Vec<String>,
    delete_files: bool,
) -> AppResult<DeleteHistoryResult> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        build_orchestrator::delete_history_items(&st, &ids, delete_files)
    })
    .await
    .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub fn artifact_reveal_in_explorer(path: String) -> AppResult<()> {
    reveal_in_explorer(std::path::Path::new(&path))?;
    Ok(())
}
