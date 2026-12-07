use crate::error::AppError;
use crate::state::AppState;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

/// 唯一固定的更新源：GitHub Releases latest.json
pub const UPDATE_ENDPOINT: &str =
    "https://github.com/TH-Going/apk-builder/releases/latest/download/latest.json";
pub const REPOSITORY_URL: &str = "https://github.com/TH-Going/apk-builder";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMetaInfo {
    pub app_name: String,
    pub version: String,
    pub repository: String,
    pub update_endpoint: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub has_update: bool,
    pub version: Option<String>,
    pub body: Option<String>,
    pub date: Option<String>,
    pub endpoint: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressPayload {
    pub phase: String, // "downloading" | "installing" | "done"
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
}

fn build_updater(
    app: &AppHandle,
    state: &AppState,
) -> Result<tauri_plugin_updater::Updater, AppError> {
    let settings = state.get_settings();
    let mut builder = app.updater_builder();

    let proxy_raw = settings.network.http_proxy.trim();
    if !proxy_raw.is_empty() {
        let proxy_url = url::Url::parse(proxy_raw).map_err(|e| {
            AppError::coded(
                "UPDATER_PROXY_INVALID",
                format!("系统设置中的 HTTP 代理地址格式无效：{e}"),
                Some("请检查「系统设置 → HTTP / HTTPS 代理」格式，例如 http://127.0.0.1:7890".to_string()),
                None,
            )
        })?;
        builder = builder.proxy(proxy_url);
    }

    builder.build().map_err(|e| {
        AppError::coded(
            "UPDATER_INIT_ERROR",
            format!("初始化更新客户端失败：{e}"),
            None,
            None,
        )
    })
}

fn format_updater_err(action: &str, err: tauri_plugin_updater::Error) -> AppError {
    let raw = err.to_string();
    let suggestion = if raw.contains("404") || raw.contains("Not Found") {
        "GitHub Releases 中尚未发布带 latest.json 的版本，请先通过 Tag 发布首个 Release。"
    } else if raw.to_lowercase().contains("signature") || raw.to_lowercase().contains("verify") {
        "更新包签名校验失败，请确认发布流程使用的 TAURI_SIGNING_PRIVATE_KEY 与客户端公钥一致。"
    } else {
        "请确认本机可访问 GitHub（如无法直连，可在「系统设置 → HTTP / HTTPS 代理」填写本地代理地址）。"
    };
    AppError::coded(
        "UPDATER_ERROR",
        format!("{action}失败：{raw}"),
        Some(suggestion.to_string()),
        None,
    )
}

#[tauri::command]
pub fn app_get_meta() -> AppMetaInfo {
    AppMetaInfo {
        app_name: "apk-builder".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        repository: REPOSITORY_URL.to_string(),
        update_endpoint: UPDATE_ENDPOINT.to_string(),
    }
}

/// 前端首帧就绪后展示主窗口，彻底消除 WebView2 冷启动白屏闪烁
#[tauri::command]
pub fn app_window_ready(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub async fn updater_check(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateCheckResult, AppError> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let updater = build_updater(&app, &state)?;
    let maybe_update = updater
        .check()
        .await
        .map_err(|e| format_updater_err("检查更新", e))?;

    match maybe_update {
        Some(update) => Ok(UpdateCheckResult {
            current_version,
            has_update: true,
            version: Some(update.version.clone()),
            body: update.body.clone(),
            date: update.date.map(|d| d.to_string()),
            endpoint: UPDATE_ENDPOINT.to_string(),
        }),
        None => Ok(UpdateCheckResult {
            current_version,
            has_update: false,
            version: None,
            body: None,
            date: None,
            endpoint: UPDATE_ENDPOINT.to_string(),
        }),
    }
}

#[tauri::command]
pub async fn updater_install(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    if state.has_running_build() {
        return Err(AppError::coded(
            "UPDATER_BUILD_IN_PROGRESS",
            "当前有正在进行的打包任务，暂不允许安装更新并重启",
            Some("请等待打包完成或先点击「停止构建」后再升级。".to_string()),
            None,
        ));
    }

    let updater = build_updater(&app, &state)?;
    let maybe_update = updater
        .check()
        .await
        .map_err(|e| format_updater_err("检查更新", e))?;

    let Some(update) = maybe_update else {
        return Ok(false);
    };

    let downloaded_acc = Arc::new(AtomicU64::new(0));
    let last_emitted_pct = Arc::new(AtomicU8::new(255));
    let last_emitted_at = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1)));
    let app_for_chunk = app.clone();
    let acc_for_chunk = downloaded_acc.clone();
    let pct_for_chunk = last_emitted_pct.clone();
    let time_for_chunk = last_emitted_at.clone();
    let app_for_finish = app.clone();
    let gradle_home_for_finish = state.get_settings().gradle_user_home_dir();

    update
        .download_and_install(
            move |chunk_len, content_len| {
                let total_downloaded =
                    acc_for_chunk.fetch_add(chunk_len as u64, Ordering::Relaxed) + chunk_len as u64;
                let percent = content_len.and_then(|total| {
                    if total > 0 {
                        Some(((total_downloaded.saturating_mul(100)) / total).min(100) as u8)
                    } else {
                        None
                    }
                });

                // 节流：每变化 >= 1% 或距上次发射 >= 100ms 才推送前端，避免每个 HTTP chunk 轰炸 IPC
                let pct_changed = percent
                    .map(|p| p != pct_for_chunk.load(Ordering::Relaxed))
                    .unwrap_or(false);
                let mut should_emit = percent == Some(100);
                if !should_emit {
                    if let Ok(mut last) = time_for_chunk.try_lock() {
                        if last.elapsed() >= Duration::from_millis(100) || pct_changed {
                            *last = Instant::now();
                            should_emit = true;
                        }
                    }
                }
                if !should_emit {
                    return;
                }
                if let Some(p) = percent {
                    pct_for_chunk.store(p, Ordering::Relaxed);
                }

                let _ = app_for_chunk.emit(
                    "updater:progress",
                    UpdateProgressPayload {
                        phase: "downloading".to_string(),
                        downloaded: total_downloaded,
                        total: content_len,
                        percent,
                    },
                );
            },
            move || {
                let _ = crate::utils::process::kill_owned_gradle_kotlin_daemons_sync(
                    &gradle_home_for_finish,
                    None,
                );
                let _ = app_for_finish.emit(
                    "updater:progress",
                    UpdateProgressPayload {
                        phase: "installing".to_string(),
                        downloaded: 0,
                        total: None,
                        percent: Some(100),
                    },
                );
            },
        )
        .await
        .map_err(|e| format_updater_err("下载并安装更新", e))?;

    let _ = app.emit(
        "updater:progress",
        UpdateProgressPayload {
            phase: "done".to_string(),
            downloaded: 0,
            total: None,
            percent: Some(100),
        },
    );

    Ok(true)
}
