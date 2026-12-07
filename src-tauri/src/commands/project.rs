use crate::error::{AppError, AppResult};
use crate::models::project::{ManifestAndroidConfig, ProjectConfig, ScannedProjectDraft};
use crate::services::project_service;
use crate::state::AppState;
use tauri::State;

async fn run_blocking<T, F>(f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn project_list(state: State<'_, AppState>) -> AppResult<Vec<ProjectConfig>> {
    let st = state.inner().clone();
    run_blocking(move || project_service::list_projects(&st)).await
}

#[tauri::command]
pub async fn project_get(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ProjectConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::get_project(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_scan_directory(dir_path: String) -> AppResult<ScannedProjectDraft> {
    run_blocking(move || project_service::scan_directory(&dir_path)).await
}

#[tauri::command]
pub async fn project_save(
    state: State<'_, AppState>,
    project: ProjectConfig,
) -> AppResult<ProjectConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::save_project(&st, project)).await
}

#[tauri::command]
pub async fn project_duplicate(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ProjectConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::duplicate_project(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_delete(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
    let st = state.inner().clone();
    run_blocking(move || project_service::delete_project(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_inspect_resource(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ScannedProjectDraft> {
    let st = state.inner().clone();
    run_blocking(move || project_service::inspect_project_resource(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_clean_workspace(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<()> {
    let st = state.inner().clone();
    run_blocking(move || project_service::clean_workspace(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_read_manifest(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ManifestAndroidConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::read_manifest(&st, &project_id)).await
}

#[tauri::command]
pub async fn project_write_manifest(
    state: State<'_, AppState>,
    project_id: String,
    manifest: ManifestAndroidConfig,
) -> AppResult<ProjectConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::write_manifest(&st, &project_id, manifest)).await
}

#[tauri::command]
pub async fn project_relocate_directory(
    state: State<'_, AppState>,
    project_id: String,
    dir_path: String,
) -> AppResult<ProjectConfig> {
    let st = state.inner().clone();
    run_blocking(move || project_service::relocate_directory(&st, &project_id, &dir_path)).await
}
