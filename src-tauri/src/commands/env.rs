use crate::error::AppResult;
use crate::models::env::{DcloudSdkInspection, EnvStatusReport};
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use crate::services::env_service;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub fn env_get_settings(state: State<'_, AppState>) -> AppResult<GlobalSettings> {
    Ok(state.get_settings())
}

#[tauri::command]
pub async fn env_save_settings(
    state: State<'_, AppState>,
    settings: GlobalSettings,
) -> AppResult<GlobalSettings> {
    let old = state.get_settings();
    let saved = state.save_settings(settings)?;

    // 若 MCP 端口或开关变更，平滑同步本地 MCP Server 状态
    if old.mcp.enabled != saved.mcp.enabled || old.mcp.port != saved.mcp.port {
        if saved.mcp.enabled {
            crate::mcp::server::start_mcp_server(state.inner().clone(), saved.mcp.port).await?;
        } else {
            crate::mcp::server::stop_mcp_server(&state);
        }
    }
    Ok(saved)
}

#[tauri::command]
pub async fn env_check_status(state: State<'_, AppState>) -> AppResult<EnvStatusReport> {
    env_service::check_env_status(&state).await
}

#[tauri::command]
pub async fn env_install_mise_tools(
    state: State<'_, AppState>,
    tools: Vec<String>,
) -> AppResult<()> {
    env_service::install_mise_tools(&state, tools).await
}

#[tauri::command]
pub async fn env_bootstrap_android_sdk(
    state: State<'_, AppState>,
    target_dir: Option<String>,
) -> AppResult<String> {
    env_service::bootstrap_android_sdk(&state, target_dir).await
}

#[tauri::command]
pub async fn env_install_uni_compiler(state: State<'_, AppState>) -> AppResult<String> {
    env_service::install_uni_compiler(&state).await
}

#[tauri::command]
pub async fn env_install_android_components(
    state: State<'_, AppState>,
    components: Vec<String>,
) -> AppResult<()> {
    env_service::install_android_components(&state, components).await
}

#[tauri::command]
pub fn env_inspect_dcloud_sdk(sdk_root: String) -> AppResult<DcloudSdkInspection> {
    env_service::inspect_dcloud_sdk(&sdk_root)
}

#[tauri::command]
pub fn env_register_dcloud_sdk(
    state: State<'_, AppState>,
    sdk_root: String,
) -> AppResult<DcloudSdkProfile> {
    env_service::register_dcloud_sdk(&state, &sdk_root)
}

#[tauri::command]
pub fn env_remove_dcloud_sdk(state: State<'_, AppState>, sdk_id: String) -> AppResult<()> {
    env_service::remove_dcloud_sdk(&state, &sdk_id)
}
