use crate::error::{AppError, AppResult};
use crate::models::env::{DefenderExclusionStatus, DcloudSdkInspection, EnvStatusReport};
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
    let st = state.inner().clone();
    let saved = tokio::task::spawn_blocking(move || st.save_settings(settings))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))??;

    // 若 MCP 端口或开关变更，平滑同步本地 MCP Server 状态
    if old.mcp.enabled != saved.mcp.enabled || old.mcp.port != saved.mcp.port {
        if saved.mcp.enabled {
            crate::mcp::server::start_mcp_server(state.inner().clone(), saved.mcp.port).await?;
        } else {
            crate::mcp::server::stop_mcp_server(&state);
        }
    }

    // 若数据根目录变更，管理员模式下自动静默排除并通知前端重检 Defender 状态
    if old.data_root != saved.data_root {
        let st_def = state.inner().clone();
        let data_root_def = saved.data_root_path();
        tauri::async_runtime::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || {
                crate::core::defender::try_auto_exclude_if_elevated(&data_root_def)
            })
            .await;
            st_def.emit_state_synced("env", None);
        });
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
pub async fn env_inspect_dcloud_sdk(sdk_root: String) -> AppResult<DcloudSdkInspection> {
    tokio::task::spawn_blocking(move || env_service::inspect_dcloud_sdk(&sdk_root))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn env_register_dcloud_sdk(
    state: State<'_, AppState>,
    sdk_root: String,
) -> AppResult<DcloudSdkProfile> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || env_service::register_dcloud_sdk(&st, &sdk_root))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn env_remove_dcloud_sdk(state: State<'_, AppState>, sdk_id: String) -> AppResult<()> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || env_service::remove_dcloud_sdk(&st, &sdk_id))
        .await
        .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))?
}

#[tauri::command]
pub async fn env_add_defender_exclusion(
    state: State<'_, AppState>,
) -> AppResult<DefenderExclusionStatus> {
    env_service::add_defender_exclusion(&state).await
}
