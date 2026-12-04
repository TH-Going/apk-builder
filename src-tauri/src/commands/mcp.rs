use crate::error::AppResult;
use crate::mcp::prompt_gen::build_ai_setup_prompt;
use crate::mcp::server::{start_mcp_server, stop_mcp_server};
use crate::mcp::tools::{catalog_meta, McpToolMeta};
use crate::models::env::McpStatusInfo;
use crate::state::AppState;
use tauri::State;

#[tauri::command]
pub fn mcp_get_status(state: State<'_, AppState>) -> AppResult<McpStatusInfo> {
    let settings = state.get_settings();
    let (running, port) = state.is_mcp_running();
    Ok(McpStatusInfo {
        enabled: settings.mcp.enabled,
        running,
        port,
        url: format!("http://127.0.0.1:{port}/mcp"),
        tools_count: catalog_meta().len(),
    })
}

#[tauri::command]
pub async fn mcp_toggle_service(
    state: State<'_, AppState>,
    enabled: bool,
    port: Option<u16>,
) -> AppResult<McpStatusInfo> {
    let mut settings = state.get_settings();
    settings.mcp.enabled = enabled;
    if let Some(p) = port {
        settings.mcp.port = p;
    }
    let target_port = settings.mcp.port;

    if enabled {
        start_mcp_server(state.inner().clone(), target_port).await?;
    } else {
        stop_mcp_server(&state);
    }

    state.save_settings(settings)?;
    mcp_get_status(state)
}

#[tauri::command]
pub fn mcp_get_ai_setup_prompt(state: State<'_, AppState>) -> String {
    build_ai_setup_prompt(&state)
}

#[tauri::command]
pub fn mcp_list_catalog() -> Vec<McpToolMeta> {
    catalog_meta()
}
