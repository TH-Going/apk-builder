use crate::error::{AppError, AppResult};
use crate::models::recipe::{AarInspectionResult, ModuleRecipe};
use crate::services::recipe_service;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub async fn recipe_list(state: State<'_, AppState>) -> AppResult<Vec<ModuleRecipe>> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || recipe_service::list_recipes(&st))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn recipe_upsert(
    state: State<'_, AppState>,
    recipe: ModuleRecipe,
) -> AppResult<ModuleRecipe> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || recipe_service::upsert_recipe(&st, recipe))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn recipe_delete(state: State<'_, AppState>, recipe_id: String) -> AppResult<()> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || recipe_service::delete_recipe(&st, &recipe_id))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn recipe_reload(state: State<'_, AppState>) -> AppResult<Vec<ModuleRecipe>> {
    let st = state.inner().clone();
    let list = tokio::task::spawn_blocking(move || recipe_service::list_recipes(&st))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))??;
    state.emit_state_synced("recipes", None);
    Ok(list)
}

#[tauri::command]
pub async fn plugin_inspect_aar(aar_path: String) -> AppResult<AarInspectionResult> {
    tokio::task::spawn_blocking(move || recipe_service::inspect_aar(&aar_path))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}
