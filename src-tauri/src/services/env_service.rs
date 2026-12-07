use crate::core::{android_sdk, dcloud_sdk, defender, mise, uni_compiler};
use crate::error::{AppError, AppResult};
use crate::models::env::{DefenderExclusionStatus, DcloudSdkInspection, EnvStatusReport};
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use crate::state::AppState;
use serde::Serialize;
use std::path::PathBuf;
use tauri::Emitter;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvInstallLogPayload {
    task_id: String,
    stream: String,
    line: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvDownloadProgressPayload {
    task_id: String,
    percent: u8,
    message: String,
}

pub async fn bootstrap_android_sdk(
    state: &AppState,
    target_dir: Option<String>,
) -> AppResult<String> {
    let mut settings = state.get_settings();
    let dest = target_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // 如果当前目录不存在，优先放到非 C 盘的 <data_root>/runtime/android-sdk
            let cur = PathBuf::from(&settings.android_sdk_dir);
            if cur.exists() {
                cur
            } else {
                settings.data_root_path().join("runtime").join("android-sdk")
            }
        });

    let app = state.app_handle.clone();
    let task_id = format!("android-bootstrap-{}", uuid::Uuid::new_v4().simple());

    let final_dir = android_sdk::bootstrap_cmdline_tools(&settings, &dest, |percent, msg| {
        let _ = app.emit(
            "env:download-progress",
            EnvDownloadProgressPayload {
                task_id: task_id.clone(),
                percent,
                message: msg,
            },
        );
    })
    .await?;

    let final_str = final_dir.to_string_lossy().to_string();
    settings.android_sdk_dir = final_str.clone();
    state.save_settings(settings)?;
    state.emit_state_synced("env", None);
    Ok(final_str)
}

pub async fn check_env_status(state: &AppState) -> AppResult<EnvStatusReport> {
    let settings = state.get_settings();
    let mise_bin = mise::resolve_mise_binary(&settings);

    let settings_for_ver = settings.clone();
    let settings_for_tools = settings.clone();
    let settings_for_android = settings.clone();
    let settings_for_compiler = settings.clone();
    let data_root_for_defender = settings.data_root_path();
    let mise_bin_for_ver = mise_bin.clone();
    let mise_bin_for_tools = mise_bin.clone();

    // 全部探测项并行执行（纯 Rust 直扫 mise installs + 缓存版本 + 缓存 HBuilderX 路径 + Defender 排除检测）
    let (mise_version, mise_tools, android_res, compiler, defender_status) = tokio::join!(
        async move {
            match mise_bin_for_ver.as_deref() {
                Some(bin) => mise::get_mise_version(bin, &settings_for_ver)
                    .await
                    .unwrap_or_else(|| "已发现".to_string()),
                None => "按需自动下载".to_string(),
            }
        },
        async move {
            mise::inspect_mise_tools(mise_bin_for_tools.as_deref(), &settings_for_tools).await
        },
        async move {
            tokio::task::spawn_blocking(move || {
                let android_dir = PathBuf::from(&settings_for_android.android_sdk_dir);
                let (valid, comps) = android_sdk::inspect_android_components(&android_dir);
                let sm = android_sdk::find_sdkmanager(&android_dir)
                    .map(|p| p.to_string_lossy().to_string());
                (valid, comps, sm)
            })
            .await
            .unwrap_or_else(|_| (false, Vec::new(), None))
        },
        async move {
            tokio::task::spawn_blocking(move || {
                uni_compiler::resolve_headless_compiler(&settings_for_compiler, None)
            })
            .await
            .ok()
            .flatten()
        },
        async move {
            tokio::task::spawn_blocking(move || {
                defender::check_data_root_exclusion(&data_root_for_defender)
            })
            .await
            .ok()
        }
    );

    let (android_valid, android_components, sdkmanager_path) = android_res;
    let hbx_valid = !settings.hbuilderx_cli_path.trim().is_empty()
        && PathBuf::from(&settings.hbuilderx_cli_path).exists();

    Ok(EnvStatusReport {
        mise_available: mise_bin.is_some(),
        mise_path: mise_bin.map(|p| p.to_string_lossy().to_string()),
        mise_version,
        mise_data_dir: settings
            .mise_root_dir()
            .join("data")
            .to_string_lossy()
            .to_string(),
        mise_tools,
        android_sdk_dir: settings.android_sdk_dir.clone(),
        android_sdk_valid: android_valid,
        sdkmanager_path,
        android_components,
        hbuilderx_cli_valid: hbx_valid,
        dcloud_sdks_count: settings.dcloud_sdks.len(),
        uni_compiler_available: compiler.is_some(),
        uni_compiler_source: compiler
            .as_ref()
            .map(|c| c.source_label.clone())
            .unwrap_or_else(|| "未就绪（点击右侧一键安装独立编译器）".to_string()),
        uni_compiler_path: compiler.map(|c| c.compiler_dir.to_string_lossy().to_string()),
        defender_status,
    })
}

pub async fn add_defender_exclusion(state: &AppState) -> AppResult<DefenderExclusionStatus> {
    let data_root = state.get_settings().data_root_path();
    let status = tokio::task::spawn_blocking(move || {
        defender::request_add_defender_exclusion(&data_root)
    })
    .await
    .map_err(|e| AppError::coded("TASK_JOIN_ERROR", e.to_string(), None, None))??;

    state.emit_state_synced("env", None);
    Ok(status)
}

pub async fn install_uni_compiler(state: &AppState) -> AppResult<String> {
    let settings = state.get_settings();
    let app = state.app_handle.clone();
    let task_id = format!("uni-compiler-{}", uuid::Uuid::new_v4().simple());

    let dir = uni_compiler::install_managed_uni_compiler(&settings, |stream, line| {
        let _ = app.emit(
            "env:install-log",
            EnvInstallLogPayload {
                task_id: task_id.clone(),
                stream,
                line,
            },
        );
    })
    .await?;

    state.emit_state_synced("env", None);
    Ok(dir.to_string_lossy().to_string())
}

pub async fn install_mise_tools(state: &AppState, tools: Vec<String>) -> AppResult<()> {
    let settings = state.get_settings();
    let app = state.app_handle.clone();
    let task_id = format!("mise-{}", uuid::Uuid::new_v4().simple());

    mise::install_mise_tools(&settings, &tools, |stream, line| {
        let _ = app.emit(
            "env:install-log",
            EnvInstallLogPayload {
                task_id: task_id.clone(),
                stream,
                line,
            },
        );
    })
    .await?;

    state.emit_state_synced("env", None);
    Ok(())
}

pub async fn install_android_components(
    state: &AppState,
    components: Vec<String>,
) -> AppResult<()> {
    let settings = state.get_settings();
    let app = state.app_handle.clone();
    let task_id = format!("android-{}", uuid::Uuid::new_v4().simple());

    android_sdk::install_android_components(&settings, &components, |stream, line| {
        let _ = app.emit(
            "env:install-log",
            EnvInstallLogPayload {
                task_id: task_id.clone(),
                stream,
                line,
            },
        );
    })
    .await?;

    state.emit_state_synced("env", None);
    Ok(())
}

pub fn inspect_dcloud_sdk(sdk_root: &str) -> AppResult<DcloudSdkInspection> {
    dcloud_sdk::inspect_dcloud_sdk(std::path::Path::new(sdk_root))
}

pub fn register_dcloud_sdk(state: &AppState, sdk_root: &str) -> AppResult<DcloudSdkProfile> {
    let inspection = dcloud_sdk::inspect_dcloud_sdk(std::path::Path::new(sdk_root))?;
    if !inspection.valid {
        return Err(AppError::coded(
            "INVALID_DCLOUD_SDK",
            "该目录缺少核心基础库或 assets/data",
            Some(format!(
                "缺失库：{}；assets/data：{}",
                inspection.missing_base_aars.join(", "),
                if inspection.has_assets_data { "存在" } else { "缺失" }
            )),
            None,
        ));
    }

    let mut settings: GlobalSettings = state.get_settings();
    let profile = inspection.suggested_profile;
    if let Some(existing) = settings.dcloud_sdks.iter_mut().find(|s| s.id == profile.id) {
        *existing = profile.clone();
    } else {
        settings.dcloud_sdks.push(profile.clone());
    }
    state.save_settings(settings)?;
    state.emit_state_synced("env", Some(profile.id.clone()));
    Ok(profile)
}

pub fn remove_dcloud_sdk(state: &AppState, sdk_id: &str) -> AppResult<()> {
    let mut settings = state.get_settings();
    settings.dcloud_sdks.retain(|s| s.id != sdk_id);
    state.save_settings(settings)?;
    state.emit_state_synced("env", Some(sdk_id.to_string()));
    Ok(())
}
