use crate::error::AppResult;
use crate::models::project::{ManifestAndroidConfig, ProjectConfig, ScannedProjectDraft};
use crate::services::project_service;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub fn project_list(state: State<'_, AppState>) -> AppResult<Vec<ProjectConfig>> {
    project_service::list_projects(&state)
}

#[tauri::command]
pub fn project_get(state: State<'_, AppState>, project_id: String) -> AppResult<ProjectConfig> {
    project_service::get_project(&state, &project_id)
}

#[tauri::command]
pub fn project_scan_directory(dir_path: String) -> AppResult<ScannedProjectDraft> {
    project_service::scan_directory(&dir_path)
}

#[tauri::command]
pub fn project_save(
    state: State<'_, AppState>,
    project: ProjectConfig,
) -> AppResult<ProjectConfig> {
    project_service::save_project(&state, project)
}

#[tauri::command]
pub fn project_duplicate(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ProjectConfig> {
    project_service::duplicate_project(&state, &project_id)
}

#[tauri::command]
pub fn project_delete(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
    project_service::delete_project(&state, &project_id)
}

#[tauri::command]
pub fn project_inspect_resource(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ScannedProjectDraft> {
    project_service::inspect_project_resource(&state, &project_id)
}

#[tauri::command]
pub fn project_clean_workspace(state: State<'_, AppState>, project_id: String) -> AppResult<()> {
    project_service::clean_workspace(&state, &project_id)
}

#[tauri::command]
pub fn project_read_manifest(
    state: State<'_, AppState>,
    project_id: String,
) -> AppResult<ManifestAndroidConfig> {
    project_service::read_manifest(&state, &project_id)
}

#[tauri::command]
pub fn project_write_manifest(
    state: State<'_, AppState>,
    project_id: String,
    manifest: ManifestAndroidConfig,
) -> AppResult<ProjectConfig> {
    project_service::write_manifest(&state, &project_id, manifest)
}

#[tauri::command]
pub fn project_relocate_directory(
    state: State<'_, AppState>,
    project_id: String,
    dir_path: String,
) -> AppResult<ProjectConfig> {
    project_service::relocate_directory(&state, &project_id, &dir_path)
}
