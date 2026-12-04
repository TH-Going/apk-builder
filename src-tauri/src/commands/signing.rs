use crate::error::AppResult;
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
pub fn signing_save_secret(
    state: State<'_, AppState>,
    project_id: String,
    store_password: String,
    key_password: String,
) -> AppResult<()> {
    signing_service::save_secret(&state, &project_id, store_password, key_password)
}

#[tauri::command]
pub fn signing_has_secret(project_id: String) -> bool {
    signing_service::has_secret(&project_id)
}
