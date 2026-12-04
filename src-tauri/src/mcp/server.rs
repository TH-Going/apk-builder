use crate::error::{AppError, AppResult};
use crate::mcp::tools::{dispatch_tool, list_tools_schema};
use crate::state::{AppState, McpServerHandle};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tokio::sync::oneshot;
use tower_http::cors::CorsLayer;

/// 启动内嵌本地 MCP Server（强制仅监听 127.0.0.1 回环地址）
pub async fn start_mcp_server(state: AppState, port: u16) -> AppResult<()> {
    stop_mcp_server(&state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        AppError::coded(
            "MCP_BIND_FAILED",
            format!("无法在 127.0.0.1:{port} 启动本地 MCP 服务: {e}"),
            Some("该端口可能被占用，请在「设置」页更换监听端口后重试。".to_string()),
            None,
        )
    })?;

    let (tx, rx) = oneshot::channel::<()>();

    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_jsonrpc_handler))
        .layer(CorsLayer::permissive())
        .with_state(state.clone());

    {
        let mut guard = state.mcp_handle.lock().unwrap();
        *guard = Some(McpServerHandle {
            port,
            shutdown_tx: Some(tx),
        });
    }

    tauri::async_runtime::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });

    Ok(())
}

/// 停止本地 MCP Server
pub fn stop_mcp_server(state: &AppState) {
    let mut guard = state.mcp_handle.lock().unwrap();
    if let Some(mut handle) = guard.take() {
        if let Some(tx) = handle.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn health_handler() -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "server": "apk-builder",
        "transport": "streamable-http"
    }))
}

async fn mcp_jsonrpc_handler(
    State(state): State<AppState>,
    Json(req): Json<Value>,
) -> impl IntoResponse {
    let id = req.get("id").cloned();
    let method = req
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    // JSON-RPC Notification（无 id）直接返回 202
    if id.is_none() || method.starts_with("notifications/") {
        return (StatusCode::ACCEPTED, Json(json!({}))).into_response();
    }
    let req_id = id.unwrap();

    match method {
        "initialize" => {
            let resp = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "apk-builder",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            });
            (StatusCode::OK, Json(resp)).into_response()
        }
        "ping" => (
            StatusCode::OK,
            Json(json!({ "jsonrpc": "2.0", "id": req_id, "result": {} })),
        )
            .into_response(),
        "tools/list" => (
            StatusCode::OK,
            Json(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "tools": list_tools_schema()
                }
            })),
        )
            .into_response(),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(json!({}));
            let tool_name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));

            match dispatch_tool(&state, tool_name, arguments).await {
                Ok(data) => {
                    let pretty = serde_json::to_string_pretty(&data).unwrap_or_default();
                    (
                        StatusCode::OK,
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {
                                "content": [
                                    { "type": "text", "text": pretty }
                                ],
                                "structuredContent": data,
                                "isError": false
                            }
                        })),
                    )
                        .into_response()
                }
                Err(err_msg) => (
                    StatusCode::OK,
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [
                                { "type": "text", "text": err_msg }
                            ],
                            "isError": true
                        }
                    })),
                )
                    .into_response(),
            }
        }
        _ => (
            StatusCode::OK,
            Json(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            })),
        )
            .into_response(),
    }
}
