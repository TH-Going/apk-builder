use crate::error::{AppError, AppResult};
use crate::models::signing::{GenerateKeystoreRequest, KeystoreInspectResult};
use crate::services::signing_service;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub async fn signing_generate_keystore(
    state: State<'_, AppState>,
    req: GenerateKeystoreRequest,
) -> AppResult<KeystoreInspectResult> {
    signing_service::generate_keystore(&state, req).await
}

#[tauri::command]
pub async fn signing_inspect_keystore(
    state: State<'_, AppState>,
    keystore_path: String,
    preferred_alias: String,
    store_password: Option<String>,
    project_id: Option<String>,
) -> AppResult<KeystoreInspectResult> {
    signing_service::inspect_keystore(
        &state,
        &keystore_path,
        &preferred_alias,
        store_password.as_deref(),
        project_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn signing_save_secret(
    state: State<'_, AppState>,
    project_id: String,
    store_password: String,
    key_password: String,
) -> AppResult<()> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        signing_service::save_secret(&st, &project_id, store_password, key_password)
    })
    .await
    .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn signing_has_secret(project_id: String) -> bool {
    tokio::task::spawn_blocking(move || signing_service::has_secret(&project_id))
        .await
        .unwrap_or(false)
}
