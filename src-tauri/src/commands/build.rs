use crate::error::AppResult;
use crate::models::build::{
    BuildHistoryItem, BuildLogsPage, BuildStatusSnapshot, PreflightReport,
};
use crate::services::build_orchestrator;
use crate::state::AppState;
use crate::utils::process::reveal_in_explorer;
use tauri::State;

#[tauri::command]
pub fn build_preflight_check(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<PreflightReport> {
    build_orchestrator::preflight_check(&state, &project_id)
}

#[tauri::command]
pub async fn build_start(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<BuildStatusSnapshot> {
    build_orchestrator::start_build(&state, &project_id)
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
pub fn build_get_history(
    state: State<'_, AppState>,
    project_id: Option<String>,
) -> AppResult<Vec<BuildHistoryItem>> {
    build_orchestrator::get_history(&state, project_id.as_deref())
}

#[tauri::command]
pub fn artifact_reveal_in_explorer(path: String) -> AppResult<()> {
    reveal_in_explorer(std::path::Path::new(&path))?;
    Ok(())
}
