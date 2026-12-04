use crate::error::AppResult;
use crate::models::recipe::{AarInspectionResult, ModuleRecipe};
use crate::services::recipe_service;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub fn recipe_list(state: State<'_, AppState>) -> AppResult<Vec<ModuleRecipe>> {
    recipe_service::list_recipes(&state)
}

#[tauri::command]
pub fn recipe_upsert(
    state: State<'_, AppState>,
    recipe: ModuleRecipe,
) -> AppResult<ModuleRecipe> {
    recipe_service::upsert_recipe(&state, recipe)
}

#[tauri::command]
pub fn recipe_delete(state: State<'_, AppState>, recipe_id: String) -> AppResult<()> {
    recipe_service::delete_recipe(&state, &recipe_id)
}

#[tauri::command]
pub fn recipe_reload(state: State<'_, AppState>) -> AppResult<Vec<ModuleRecipe>> {
    let list = recipe_service::list_recipes(&state)?;
    state.emit_state_synced("recipes", None);
    Ok(list)
}

#[tauri::command]
pub fn plugin_inspect_aar(aar_path: String) -> AppResult<AarInspectionResult> {
    recipe_service::inspect_aar(&aar_path)
}
