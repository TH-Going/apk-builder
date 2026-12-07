use crate::core::{
    archiver, dcloud_sdk, defender, gradle_runner, icon_processor, keytool, mise, resource_loader,
    uniappx_builder, workspace,
};
use crate::error::{AppError, AppResult};
use crate::models::build::{
    BuildDiagnosis, BuildHistoryItem, BuildLogEntry, BuildLogsPage, BuildStatusSnapshot,
    DeleteHistoryResult, PreflightCheckItem, PreflightReport,
};
use crate::models::project::ResourceSource;
use crate::services::{project_service, recipe_service};
use crate::state::{now_epoch_ms, ActiveBuildTask, AppState, MAX_IN_MEMORY_LOG_LINES};
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use crate::utils::process::{
    kill_owned_gradle_kotlin_daemons_sync, kill_process_tree,
    parse_gradle_version_from_wrapper_props, reveal_in_explorer, stop_gradle_daemons_sync,
};
use chrono::Local;
use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::Emitter;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildStageEvent {
    build_id: String,
    project_id: String,
    stage_index: i32,
    stage_name: String,
    progress: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildLogsBatchEvent {
    build_id: String,
    project_id: String,
    entries: Vec<BuildLogEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildStartedEvent {
    snapshot: BuildStatusSnapshot,
    source: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildFinishedEvent {
    snapshot: BuildStatusSnapshot,
}

fn is_valid_application_id(pkg: &str) -> bool {
    let pkg = pkg.trim();
    if pkg.is_empty() || pkg.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let parts: Vec<&str> = pkg.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|seg| {
        let mut chars = seg.chars();
        match chars.next() {
            Some(first) if first.is_ascii_alphabetic() => {
                chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            }
            _ => false,
        }
    })
}

fn normalize_fingerprint(val: &str) -> String {
    val.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn validate_dcloud_appkey(
    appkey: &str,
    signing: &crate::models::signing::SigningMetadata,
) -> Result<(), String> {
    let key = appkey.trim();
    if key.is_empty() {
        return Err(
            "尚未填写 DCloud AppKey，请使用「Android 包名 + 证书 SHA1 + AppID」前往 DCloud 开发者中心（dev.dcloud.net.cn）生成离线打包 AppKey。"
                .to_string(),
        );
    }

    let key_hex = normalize_fingerprint(key);
    let matches_cert_fp = [signing.sha1.as_str(), signing.md5.as_str(), signing.sha256.as_str()]
        .iter()
        .map(|fp| normalize_fingerprint(fp))
        .any(|fp| !fp.is_empty() && fp == key_hex);

    if key.contains(':') || matches_cert_fp {
        return Err(
            "检测到 DCloud AppKey 误填为签名证书指纹（SHA1/MD5/SHA256）。SHA1 仅用于去 DCloud 开发者中心申请，请填入后台生成的 32 位纯字符离线打包 AppKey。"
                .to_string(),
        );
    }

    if key.chars().any(|c| c.is_whitespace())
        || key.len() != 32
        || !key.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(
            "DCloud AppKey 格式无效：应为 DCloud 开发者中心生成的 32 位字母数字字符串（不含冒号或空格）。"
                .to_string(),
        );
    }

    Ok(())
}

fn is_uniappx_kind(kind: &str) -> bool {
    kind.starts_with("uniappx")
}

fn sdk_kind_matches_project(proj_kind: &str, sdk_kind: &str) -> bool {
    match proj_kind {
        "uniappx_vapor" => sdk_kind == "uniappx_vapor",
        "uniappx_vdom" => sdk_kind == "uniappx_vdom",
        "uniappx" => sdk_kind.starts_with("uniappx"),
        _ => sdk_kind.is_empty() || sdk_kind == "uniapp",
    }
}

fn project_kind_label(proj_kind: &str) -> &'static str {
    match proj_kind {
        "uniappx_vapor" => "uni-app x (Vapor 蒸汽模式)",
        "uniappx_vdom" => "uni-app x (VDOM 模式)",
        "uniappx" => "uni-app x",
        _ => "传统 uni-app",
    }
}

/// 执行构建前置预检
pub fn preflight_check(state: &AppState, project_id: &str) -> AppResult<PreflightReport> {
    let settings = state.get_settings();
    let proj = project_service::get_project(state, project_id)?;
    let recipes = recipe_service::list_recipes(state)?;

    let mut items = Vec::new();

    // 1. DCloud 离线 SDK Profile 检查（含 uni-app / uni-app x Vapor / uni-app x VDOM 精准对齐校验）
    let sdk = settings
        .dcloud_sdks
        .iter()
        .find(|s| s.id == proj.sdk_profile_id);
    let sdk_dir_ok = sdk
        .map(|s| PathBuf::from(&s.sdk_root).exists())
        .unwrap_or(false);
    let is_uniappx_proj = is_uniappx_kind(&proj.project_kind);
    let sdk_kind_matches = sdk
        .map(|s| sdk_kind_matches_project(&proj.project_kind, &s.sdk_kind))
        .unwrap_or(false);
    let dcloud_sdk_ok = sdk.is_some() && sdk_dir_ok && sdk_kind_matches;
    items.push(PreflightCheckItem {
        key: "dcloud_sdk".to_string(),
        title: match proj.project_kind.as_str() {
            "uniappx_vapor" => "uni-app x (Vapor) 原生离线 SDK".to_string(),
            "uniappx_vdom" => "uni-app x (VDOM) 原生离线 SDK".to_string(),
            "uniappx" => "uni-app x 原生离线 SDK".to_string(),
            _ => "DCloud 离线 SDK".to_string(),
        },
        ok: dcloud_sdk_ok,
        level: if dcloud_sdk_ok { "ok" } else { "error" }.to_string(),
        detail: match sdk {
            Some(s) if !sdk_dir_ok => format!(
                "绑定的离线 SDK 目录不存在：{}，请重新导入。",
                s.sdk_root
            ),
            Some(s) if !sdk_kind_matches && proj.project_kind == "uniappx_vapor" => format!(
                "当前项目是 uni-app x (Vapor 蒸汽模式) 工程，不能使用「{}」。请前往「环境与 SDK」导入 uni-app x Vapor 原生 SDK 并在顶部切换绑定。",
                s.label
            ),
            Some(s) if !sdk_kind_matches && proj.project_kind == "uniappx_vdom" => format!(
                "当前项目是 uni-app x (VDOM 模式) 工程，不能使用「{}」。请前往「环境与 SDK」导入 uni-app x VDOM 原生 SDK 并在顶部切换绑定。",
                s.label
            ),
            Some(s) if !sdk_kind_matches && is_uniappx_proj => format!(
                "当前项目是 uni-app x 工程，不能使用传统 uni-app SDK（{}）。请前往「环境与 SDK」导入 uni-app x 原生 SDK（Vapor 或 VDOM 模式）并在顶部切换绑定。",
                s.label
            ),
            Some(s) if !sdk_kind_matches => format!(
                "当前项目是传统 uni-app 工程，不能绑定 uni-app x 原生 SDK（{}），请在顶部切换为传统 uni-app 离线 SDK。",
                s.label
            ),
            Some(s) => format!(
                "已绑定 {}（compileSdk {} / Gradle {}）",
                s.label, s.default_compile_sdk, s.gradle_version
            ),
            None => match proj.project_kind.as_str() {
                "uniappx_vapor" => "尚未绑定 uni-app x (Vapor) 原生 SDK，请前往「环境与 SDK」下载并导入 Vapor 模式原生 SDK 并在顶部选择。".to_string(),
                "uniappx_vdom" => "尚未绑定 uni-app x (VDOM) 原生 SDK，请前往「环境与 SDK」下载并导入 VDOM 模式原生 SDK 并在顶部选择。".to_string(),
                "uniappx" => "尚未绑定 uni-app x 原生 SDK，请前往「环境与 SDK」下载并导入 uni-app x Android 原生 SDK（Vapor 或 VDOM）。".to_string(),
                _ => "尚未绑定 DCloud 离线 SDK，请先前往「环境与 SDK」导入并在顶部选择。".to_string(),
            },
        },
        suggestion: None,
        tab: "env".to_string(),
    });

    // 1.5 前端编译器版本 vs DCloud 离线 SDK 版本对齐检查（不对齐时提醒并告知处理方法，允许用户忽略继续构建）
    if let Some(s) = sdk.filter(|_| sdk_dir_ok) {
        let sdk_ver = dcloud_sdk::extract_sdk_version(s);
        let probe = resource_loader::probe_compiler_version(&proj, &settings);
        let already_ignored = probe.manifest_ignore_version || proj.ignore_runtime_version_mismatch;
        match (probe.compiler_version, sdk_ver) {
            (Some(cv), Some(sv)) => {
                if dcloud_sdk::is_runtime_version_aligned(&cv, &sv) {
                    items.push(PreflightCheckItem {
                        key: "runtime_version".to_string(),
                        title: "编译器与离线 SDK 版本对齐".to_string(),
                        ok: true,
                        level: "ok".to_string(),
                        detail: format!(
                            "前端编译版本（{cv}，来源：{}）与当前离线 SDK（{sv}）已对齐。",
                            probe.source
                        ),
                        suggestion: None,
                        tab: "env".to_string(),
                    });
                } else {
                    let detail = if already_ignored {
                        format!(
                            "前端编译版本（{cv}，来源：{}）与当前离线 SDK（{sv}）不一致。已启用 ignoreVersion 忽略手机端提示弹窗，但跨度较大时仍可能引起运行异常。",
                            probe.source
                        )
                    } else {
                        format!(
                            "前端编译版本（{cv}，来源：{}）与当前离线 SDK（{sv}）不一致，装机启动时将弹出「HTML5+ Runtime 版本不匹配」警告，跨度较大时可能引起白屏或功能异常。",
                            probe.source
                        )
                    };
                    let suggestion = format!(
                        "处理方法（本项可忽略，但建议尽快对齐）：\n\
                        1. 推荐（根本解决）：前往「环境与 SDK」下载并切换为 {cv} 对应的 DCloud 离线 SDK，或将前端 @dcloudio/* CLI / 无头编译器版本对齐至 {sv}；\n\
                        2. 若已换新版 SDK 仍提示旧版本，请在基础配置页先执行「清理缓存」清除残留旧 AAR；\n\
                        3. 若仅小版本差异且实测无异常，可在下方勾选「打包时自动写入 ignoreVersion: true」，或在前端 manifest.json 的 app-plus.compatible 下设置 \"ignoreVersion\": true 屏蔽启动弹窗。"
                    );
                    items.push(PreflightCheckItem {
                        key: "runtime_version".to_string(),
                        title: "编译器与离线 SDK 版本未对齐（可忽略）".to_string(),
                        ok: true,
                        level: "warning".to_string(),
                        detail,
                        suggestion: Some(suggestion),
                        tab: "env".to_string(),
                    });
                }
            }
            (None, Some(sv)) => {
                items.push(PreflightCheckItem {
                    key: "runtime_version".to_string(),
                    title: "编译器与离线 SDK 版本对齐".to_string(),
                    ok: true,
                    level: "ok".to_string(),
                    detail: format!(
                        "当前离线 SDK 版本为 {sv}；暂未从前端目录预读到编译版本号（来源：{}），将在打包编译产出 www/manifest.json 后自动复核。",
                        probe.source
                    ),
                    suggestion: None,
                    tab: "resource".to_string(),
                });
            }
            _ => {}
        }
    }

    // 2. Android SDK (ANDROID_HOME) 及对应 Platform 检查
    let android_dir = PathBuf::from(&settings.android_sdk_dir);
    let android_dir_exists = !settings.android_sdk_dir.trim().is_empty() && android_dir.exists();
    let req_platform = android_dir
        .join("platforms")
        .join(format!("android-{}", proj.compile_sdk));
    let android_ok = android_dir_exists && req_platform.exists();
    items.push(PreflightCheckItem {
        key: "android_sdk".to_string(),
        title: "Android SDK（ANDROID_HOME）".to_string(),
        ok: android_ok,
        level: if android_ok { "ok" } else { "error" }.to_string(),
        detail: if !android_dir_exists {
            format!(
                "Android SDK 目录不存在：{}（未安装 Android Studio 请前往「环境与 SDK」一键下载轻量 Command-line Tools）",
                settings.android_sdk_dir
            )
        } else if !req_platform.exists() {
            format!(
                "已找到 Android SDK，但缺少 platforms;android-{}，请前往「环境与 SDK」点击安装该组件。",
                proj.compile_sdk
            )
        } else {
            format!(
                "已就绪（platforms;android-{} 已安装，路径：{}）",
                proj.compile_sdk, settings.android_sdk_dir
            )
        },
        suggestion: None,
        tab: "env".to_string(),
    });

    // 2. AppKey 与包名 / AppID（uni-app x 使用 DCLOUD_UNI_APPID，不强制传统 5+ AppKey）
    let pkg_ok = is_valid_application_id(&proj.application_id);
    let app_id_ok = proj.app_id.trim().starts_with("__UNI__");
    let appkey_check = if is_uniappx_proj {
        Ok(())
    } else {
        validate_dcloud_appkey(&proj.dcloud_appkey, &proj.signing)
    };
    let appkey_ok = pkg_ok && app_id_ok && appkey_check.is_ok();
    let appkey_detail = if !pkg_ok {
        format!(
            "Android 包名（applicationId）无效或为空：\"{}\"，请填写标准包名（如 uni.app.UNIA036E51），且需与 DCloud 后台一致。",
            proj.application_id.trim()
        )
    } else if !app_id_ok {
        format!(
            "appid（{}）无效，应为 __UNI__ 开头且与 manifest.json 一致。",
            proj.app_id.trim()
        )
    } else if let Err(reason) = appkey_check {
        reason
    } else if is_uniappx_proj {
        format!(
            "uni-app x 标识校验通过：DCLOUD_UNI_APPID={} / 包名={}",
            proj.app_id.trim(),
            proj.application_id.trim()
        )
    } else {
        format!(
            "appid: {} / 包名: {} / AppKey 格式校验通过",
            proj.app_id.trim(),
            proj.application_id.trim()
        )
    };
    items.push(PreflightCheckItem {
        key: "appkey".to_string(),
        title: "DCloud AppKey 与应用标识".to_string(),
        ok: appkey_ok,
        level: if appkey_ok { "ok" } else { "error" }.to_string(),
        detail: appkey_detail,
        suggestion: None,
        tab: "basic".to_string(),
    });

    // 3. API 兼容规则
    let min_sdk_ok = proj.min_sdk >= 21;
    items.push(PreflightCheckItem {
        key: "minsdk".to_string(),
        title: "Android API 兼容性规则".to_string(),
        ok: min_sdk_ok,
        level: if min_sdk_ok { "ok" } else { "error" }.to_string(),
        detail: if proj.target_sdk >= 34 {
            format!(
                "minSdk={} 通过；targetSdk={} 将自动注入 useLegacyPackaging true",
                proj.min_sdk, proj.target_sdk
            )
        } else {
            format!("minSdk={}，targetSdk={}", proj.min_sdk, proj.target_sdk)
        },
        suggestion: None,
        tab: "basic".to_string(),
    });

    // 4. 签名证书检查（Debug 可豁免，但已配正式证书时自动复用以匹配 DCloud AppKey）
    let need_signing = proj.build_type != "debug";
    let has_sec = keytool::has_signing_secret(&proj.id);
    let has_valid_keystore = !proj.signing.keystore_path.trim().is_empty()
        && PathBuf::from(&proj.signing.keystore_path).exists()
        && !proj.signing.key_alias.trim().is_empty()
        && has_sec;
    let signing_ok = !need_signing || has_valid_keystore;
    items.push(PreflightCheckItem {
        key: "signing".to_string(),
        title: "签名证书与安全凭据".to_string(),
        ok: signing_ok,
        level: if signing_ok { "ok" } else { "error" }.to_string(),
        detail: if !need_signing {
            if has_valid_keystore {
                format!(
                    "当前为 Debug 调试包，将自动复用项目正式签名证书（Alias: {}），保证与 DCloud AppKey 绑定的 SHA1 一致。",
                    proj.signing.key_alias
                )
            } else {
                "当前为 Debug 调试包，未配置正式证书将使用默认调试签名（若 DCloud AppKey 绑定正式证书 SHA1，安装运行可能提示 appkey 错误）。"
                    .to_string()
            }
        } else if signing_ok {
            format!(
                "Keystore 就绪，密码已安全托管于 Windows 凭据管理器（Alias: {}）",
                proj.signing.key_alias
            )
        } else {
            "缺少有效的 .jks 证书路径、Alias 或未保存凭据密码，请在「签名证书」页配置。".to_string()
        },
        suggestion: None,
        tab: "signing".to_string(),
    });

    // 5. 三方模块必填参数
    let mut missing = Vec::new();
    for (rid, st) in &proj.enabled_recipes {
        if !st.enabled {
            continue;
        }
        if let Some(recipe) = recipes.iter().find(|r| &r.id == rid) {
            for f in &recipe.fields {
                if f.required {
                    let val = st.params.get(&f.key).map(|s| s.trim()).unwrap_or("");
                    if val.is_empty() {
                        missing.push(format!("{} -> {}", recipe.name, f.label));
                    }
                }
            }
        }
    }
    let recipes_ok = missing.is_empty();
    items.push(PreflightCheckItem {
        key: "recipes".to_string(),
        title: "三方模块配方必填参数".to_string(),
        ok: recipes_ok,
        level: if recipes_ok { "ok" } else { "error" }.to_string(),
        detail: if recipes_ok {
            "所有已启用三方模块的必填参数均已就绪。".to_string()
        } else {
            format!("缺少必填项：{}", missing.join("、"))
        },
        suggestion: None,
        tab: "plugins".to_string(),
    });

    let passed = items.iter().all(|i| i.ok);
    let has_warnings = items.iter().any(|i| i.level == "warning");
    Ok(PreflightReport {
        passed,
        has_warnings,
        items,
    })
}

/// 启动异步 5 阶段离线打包流水线（默认来源标记为 UI）
pub fn start_build(state: &AppState, project_id: &str) -> AppResult<BuildStatusSnapshot> {
    start_build_with_source(state, project_id, "ui")
}

/// 启动异步 5 阶段离线打包流水线并指明触发来源（"ui" | "mcp"）
pub fn start_build_with_source(
    state: &AppState,
    project_id: &str,
    source: &str,
) -> AppResult<BuildStatusSnapshot> {
    let settings = state.get_settings();
    let proj = project_service::get_project(state, project_id)?;

    // 检查并发互斥（同项目禁止并行；串行模式下全局仅允许 1 个活跃构建）
    {
        let guard = state.builds.lock().unwrap();
        for task in guard.values() {
            if task.snapshot.status == "running" {
                if task.snapshot.project_id == proj.id {
                    return Err(AppError::coded(
                        "BUILD_ALREADY_RUNNING",
                        format!("项目「{}」正在打包中，请等待完成或先停止。", proj.display_name),
                        None,
                        None,
                    ));
                }
                if settings.build_concurrency == "serial" {
                    return Err(AppError::coded(
                        "BUILD_QUEUE_BUSY",
                        format!(
                            "当前处于串行构建模式，项目「{}」正在构建中。",
                            task.snapshot.project_name
                        ),
                        Some("等待其完成，或在「设置」中切换为允许并行。".to_string()),
                        None,
                    ));
                }
            }
        }
    }

    let build_id = format!("b-{}", uuid::Uuid::new_v4().simple());
    let trigger_source = source.to_string();
    let initial_snapshot = BuildStatusSnapshot {
        build_id: build_id.clone(),
        project_id: proj.id.clone(),
        project_name: proj.display_name.clone(),
        status: "running".to_string(),
        stage_index: 0,
        stage_name: "环境与资源准备".to_string(),
        progress: 5,
        result_apk: None,
        diagnosis: None,
        total_log_lines: 0,
        trigger_source: Some(trigger_source.clone()),
    };

    let cancel_token = CancellationToken::new();
    let child_pid = Arc::new(Mutex::new(None));

    {
        let mut guard = state.builds.lock().unwrap();
        guard.insert(
            build_id.clone(),
            ActiveBuildTask {
                snapshot: initial_snapshot.clone(),
                logs: VecDeque::with_capacity(512),
                cancel_token: cancel_token.clone(),
                child_pid: child_pid.clone(),
                created_at_ms: now_epoch_ms(),
            },
        );
        *state.latest_build_id.lock().unwrap() = Some(build_id.clone());
    }
    state.prune_finished_builds();

    // 在异步流水线启动前先广播 build:started，确保严格早于 stage-changed / logs-batch 到达前端
    let _ = state.app_handle.emit(
        "build:started",
        BuildStartedEvent {
            snapshot: initial_snapshot.clone(),
            source: trigger_source.clone(),
        },
    );

    let state_bg = state.clone();
    let build_id_bg = build_id.clone();
    tauri::async_runtime::spawn(async move {
        execute_pipeline(
            state_bg,
            build_id_bg,
            proj,
            trigger_source,
            cancel_token,
            child_pid,
        )
        .await;
    });

    Ok(initial_snapshot)
}

async fn execute_pipeline(
    state: AppState,
    build_id: String,
    proj: crate::models::project::ProjectConfig,
    trigger_source: String,
    cancel_token: CancellationToken,
    child_pid: Arc<Mutex<Option<u32>>>,
) {
    let started = Instant::now();
    let settings = state.get_settings();
    let project_id = proj.id.clone();

    // 批量日志聚合器：每 50ms 或满 32 行合并推一次 IPC 事件，并同步缓冲落盘到 <workspace>/last-build.log
    let log_file_path = settings.workspaces_dir().join(&proj.id).join("last-build.log");
    let (log_tx, mut log_rx) = mpsc::unbounded_channel::<BuildLogEntry>();
    let flush_state = state.clone();
    let flush_build_id = build_id.clone();
    let flush_project_id = project_id.clone();
    let flush_log_path = log_file_path.clone();

    let flush_handle = tauri::async_runtime::spawn(async move {
        let mut log_file = flush_log_path
            .parent()
            .and_then(|p| std::fs::create_dir_all(p).ok())
            .and_then(|_| std::fs::File::create(&flush_log_path).ok())
            .map(std::io::BufWriter::new);

        let mut batch: Vec<BuildLogEntry> = Vec::with_capacity(32);
        let mut ticker = tokio::time::interval(Duration::from_millis(50));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let emit_batch = |batch: &mut Vec<BuildLogEntry>,
                          log_file: &mut Option<std::io::BufWriter<std::fs::File>>| {
            if batch.is_empty() {
                return;
            }
            if let Some(ref mut writer) = log_file {
                for e in batch.iter() {
                    let _ = writeln!(writer, "[{}] [{}] {}", e.ts, e.level, e.text);
                }
                let _ = writer.flush();
            }
            {
                let mut guard = flush_state.builds.lock().unwrap();
                if let Some(task) = guard.get_mut(&flush_build_id) {
                    for e in batch.iter() {
                        if task.logs.len() >= MAX_IN_MEMORY_LOG_LINES {
                            task.logs.pop_front();
                        }
                        task.logs.push_back(e.clone());
                    }
                    task.snapshot.total_log_lines += batch.len();
                }
            }
            let payload_entries = std::mem::take(batch);
            let _ = flush_state.app_handle.emit(
                "build:logs-batch",
                BuildLogsBatchEvent {
                    build_id: flush_build_id.clone(),
                    project_id: flush_project_id.clone(),
                    entries: payload_entries,
                },
            );
        };

        loop {
            tokio::select! {
                maybe_entry = log_rx.recv() => {
                    match maybe_entry {
                        Some(entry) => {
                            batch.push(entry);
                            if batch.len() >= 32 {
                                emit_batch(&mut batch, &mut log_file);
                            }
                        }
                        None => {
                            emit_batch(&mut batch, &mut log_file);
                            break;
                        }
                    }
                }
                _ = ticker.tick() => {
                    emit_batch(&mut batch, &mut log_file);
                }
            }
        }
    });

    let push_log = {
        let tx = log_tx.clone();
        move |level: &str, text: String| {
            let entry = BuildLogEntry {
                ts: Local::now().format("%H:%M:%S%.3f").to_string(),
                level: level.to_string(),
                text,
            };
            let _ = tx.send(entry);
        }
    };

    let set_stage = |idx: i32, name: &str, progress: u8| {
        if let Some(task) = state.builds.lock().unwrap().get_mut(&build_id) {
            task.snapshot.stage_index = idx;
            task.snapshot.stage_name = name.to_string();
            task.snapshot.progress = progress;
        }
        let _ = state.app_handle.emit(
            "build:stage-changed",
            BuildStageEvent {
                build_id: build_id.clone(),
                project_id: project_id.clone(),
                stage_index: idx,
                stage_name: name.to_string(),
                progress,
            },
        );
    };

    let res: AppResult<crate::models::build::BuildArtifactResult> = async {
        // ========== Stage 1: 环境与资源准备 ==========
        set_stage(0, "环境与资源准备", 10);
        push_log(
            "stage",
            format!("=== [Stage 1/5] 环境与资源准备 ({}) ===", proj.display_name),
        );

        let sdk = settings
            .dcloud_sdks
            .iter()
            .find(|s| s.id == proj.sdk_profile_id)
            .cloned()
            .ok_or_else(|| {
                AppError::coded(
                    "SDK_PROFILE_MISSING",
                    "未找到项目绑定的 DCloud 离线 SDK",
                    Some("请先在「环境与 SDK」页导入 DCloud Android 离线 SDK 目录。".to_string()),
                    None,
                )
            })?;

        let workspace_dir = settings.workspaces_dir().join(&proj.id);
        ensure_dir(&workspace_dir)?;

        let (node_ver, pnpm_ver) = match &proj.resource_source {
            ResourceSource::CliViteProject {
                node_version,
                package_manager,
                ..
            } => (
                node_version.as_deref(),
                if package_manager == "pnpm" {
                    Some("9")
                } else {
                    None
                },
            ),
            _ => (None, None),
        };

        // 蒸汽模式（AGP 9 / Gradle 9）强制使用 JDK 21；
        // Gradle 8.x 项目若本机已安装 temurin-21 且非手动路径模式，自动优先使用 JDK 21 跑 Gradle/Kotlin 编译器
        let gradle_major = sdk
            .gradle_version
            .split('.')
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let auto_upgraded_jdk21 = sdk.sdk_kind != "uniappx_vapor"
            && gradle_major >= 8
            && settings.mise.mode != crate::models::settings::RuntimeMode::ManualPaths
            && mise::is_tool_installed(&settings, "java", "temurin-21");
        let effective_java = if sdk.sdk_kind == "uniappx_vapor" || auto_upgraded_jdk21 {
            "temurin-21"
        } else {
            sdk.required_java.as_str()
        };

        let runtime_envs = mise::resolve_runtime_envs(
            &settings,
            &workspace_dir,
            effective_java,
            node_ver,
            pnpm_ver,
        )
        .await?;
        push_log(
            "info",
            format!(
                "  环境注入完成: JDK({})={} | ANDROID_HOME={} | GRADLE_USER_HOME={}",
                effective_java,
                runtime_envs
                    .get("JAVA_HOME")
                    .map(|s| s.as_str())
                    .unwrap_or("(系统默认)"),
                runtime_envs
                    .get("ANDROID_HOME")
                    .map(|s| s.as_str())
                    .unwrap_or("(未设置)"),
                runtime_envs
                    .get("GRADLE_USER_HOME")
                    .map(|s| s.as_str())
                    .unwrap_or("(系统默认)")
            ),
        );
        if auto_upgraded_jdk21 {
            push_log(
                "info",
                "  已自动选用本机 JDK 21 运行 Gradle/Kotlin 编译器（目标字节码仍保持 Java 1.8 兼容）"
                    .to_string(),
            );
        }

        if cancel_token.is_cancelled() {
            return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
        }

        let is_uniappx_pipeline =
            is_uniappx_kind(&proj.project_kind) || sdk.sdk_kind.starts_with("uniappx");

        if !sdk_kind_matches_project(&proj.project_kind, &sdk.sdk_kind) {
            return Err(AppError::coded(
                "SDK_KIND_MISMATCH",
                format!(
                    "当前项目是 {} 工程，无法使用离线 SDK「{}」打包",
                    project_kind_label(&proj.project_kind),
                    sdk.label
                ),
                Some("请前往「环境与 SDK」导入对应模式的离线 SDK 并在顶部切换绑定。".to_string()),
                None,
            ));
        }

        let keystore_ready = !proj.signing.keystore_path.trim().is_empty()
            && PathBuf::from(&proj.signing.keystore_path).exists()
            && !proj.signing.key_alias.trim().is_empty();
        let signing_secret = if keystore_ready {
            keytool::load_signing_secret(&proj.id)?
        } else if proj.build_type != "debug" {
            keytool::load_signing_secret(&proj.id)?
        } else {
            None
        };
        let use_custom_signing = keystore_ready && signing_secret.is_some();

        // 与 Stage 1 并发启动：Stage 3 图标/启动图切图（日志先暂存，Stage 3 节点统一按序输出）
        let res_dir = workspace_dir.join("app").join("src").join("main").join("res");
        ensure_dir(&res_dir)?;
        let icons_for_bg = proj.icons.clone();
        let res_dir_for_bg = res_dir.clone();
        let icon_handle = tokio::task::spawn_blocking(move || -> AppResult<Vec<(String, String)>> {
            let mut logs = Vec::new();
            icon_processor::process_icons(&icons_for_bg, &res_dir_for_bg, |lvl, msg| {
                logs.push((lvl.to_string(), msg));
            })?;
            Ok(logs)
        });

        // 当本次将跑耗时数秒的前端无头编译时，同时在后台并发预热 Gradle Daemon 与检测 Defender 排除状态
        let need_headless_build = if is_uniappx_pipeline {
            uniappx_builder::will_run_headless_frontend_build(
                &proj,
                &settings,
                &sdk,
                &workspace_dir,
                &runtime_envs,
            )
        } else {
            resource_loader::will_run_headless_frontend_build(
                &proj,
                &settings,
                &workspace_dir,
                &runtime_envs,
            )
        };

        let warmup_cancel = cancel_token.child_token();
        let mut warmup_handle: Option<tokio::task::JoinHandle<bool>> = None;
        let mut defender_handle: Option<
            tokio::task::JoinHandle<crate::models::env::DefenderExclusionStatus>,
        > = None;

        if need_headless_build {
            push_log(
                "info",
                "  正在后台并发预热 Gradle Daemon 与图标资源...".to_string(),
            );
            let data_root_for_def = settings.data_root_path();
            defender_handle = Some(tokio::task::spawn_blocking(move || {
                defender::check_data_root_exclusion(&data_root_for_def)
            }));

            let ws_for_warmup = workspace_dir.clone();
            let settings_for_warmup = settings.clone();
            let sdk_for_warmup = sdk.clone();
            let envs_for_warmup = runtime_envs.clone();
            let cancel_for_warmup = warmup_cancel.clone();
            let is_ux_for_warmup = is_uniappx_pipeline;
            warmup_handle = Some(tokio::spawn(async move {
                let ws_init = ws_for_warmup.clone();
                let preinit_ok = tokio::task::spawn_blocking(move || {
                    if is_ux_for_warmup {
                        uniappx_builder::preinit_gradle_wrapper_and_props(
                            &ws_init,
                            &settings_for_warmup,
                            &sdk_for_warmup,
                        )
                    } else {
                        workspace::preinit_gradle_wrapper_and_props(
                            &ws_init,
                            &settings_for_warmup,
                            &sdk_for_warmup,
                        )
                    }
                })
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or(false);

                if !preinit_ok || cancel_for_warmup.is_cancelled() {
                    return false;
                }
                gradle_runner::warmup_gradle_daemon(
                    &ws_for_warmup,
                    &envs_for_warmup,
                    cancel_for_warmup,
                )
                .await
            }));
        }

        let finish_concurrent_stage1 = |defender_h: Option<
            tokio::task::JoinHandle<crate::models::env::DefenderExclusionStatus>,
        >| async move {
            if let Some(dh) = defender_h {
                if let Ok(def) = dh.await {
                    if def.supported && def.realtime_enabled && !def.excluded {
                        return Some(format!(
                            "  提示: Windows Defender 实时防护正在扫描 {}，可在「系统设置 -> 常规与构建 -> 存储与缓存」一键加入排除列表以显著提速首编",
                            def.target_dir
                        ));
                    }
                }
            }
            None
        };

        if is_uniappx_pipeline {
            let prep_res = uniappx_builder::prepare_uniappx_resources(
                &proj,
                &settings,
                &sdk,
                &workspace_dir,
                &runtime_envs,
                Some(&cancel_token),
                Some(&child_pid),
                |lvl, msg| push_log(lvl, msg),
            )
            .await;

            if prep_res.is_err() {
                warmup_cancel.cancel();
            }
            if let Some(wh) = warmup_handle {
                let _ = wh.await;
            }
            if let Some(warn_msg) = finish_concurrent_stage1(defender_handle).await {
                push_log("warn", warn_msg);
            }
            let prepared_ux = prep_res?;

            if cancel_token.is_cancelled() {
                return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
            }

            // ========== Stage 2: uni-app x 工作区差量同步与模板重渲染 ==========
            set_stage(1, "模板重渲染", 35);
            push_log(
                "stage",
                "=== [Stage 2/5] uni-app x 工作区差量同步与 Gradle/Manifest 重渲染 ===".to_string(),
            );
            let ws_clone = workspace_dir.clone();
            let proj_clone = proj.clone();
            let settings_clone = settings.clone();
            let sdk_clone = sdk.clone();
            let log_tx_stage2 = log_tx.clone();
            tokio::task::spawn_blocking(move || {
                uniappx_builder::sync_and_render_uniappx_workspace(
                    &ws_clone,
                    &proj_clone,
                    &settings_clone,
                    &sdk_clone,
                    &prepared_ux,
                    use_custom_signing,
                    |lvl, msg| {
                        let _ = log_tx_stage2.send(BuildLogEntry {
                            ts: Local::now().format("%H:%M:%S%.3f").to_string(),
                            level: lvl.to_string(),
                            text: msg,
                        });
                    },
                )
            })
            .await
            .map_err(|e| AppError::coded("PIPELINE_JOIN_ERR", e.to_string(), None, None))??;
        } else {
            let target_apps_dir = workspace_dir
                .join("app")
                .join("src")
                .join("main")
                .join("assets")
                .join("apps");
            let sdk_version = dcloud_sdk::extract_sdk_version(&sdk);
            let prep_res = resource_loader::prepare_app_resources(
                &proj,
                &settings,
                &runtime_envs,
                &target_apps_dir,
                sdk_version.as_deref(),
                Some(&cancel_token),
                Some(&child_pid),
                |lvl, msg| push_log(lvl, msg),
            )
            .await;

            if prep_res.is_err() {
                warmup_cancel.cancel();
            }
            if let Some(wh) = warmup_handle {
                let _ = wh.await;
            }
            if let Some(warn_msg) = finish_concurrent_stage1(defender_handle).await {
                push_log("warn", warn_msg);
            }
            let uts_detected = prep_res?;

            if cancel_token.is_cancelled() {
                return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
            }

            // ========== Stage 2: 工作区差量同步与纯净模板重渲染 ==========
            set_stage(1, "模板重渲染", 35);
            push_log(
                "stage",
                "=== [Stage 2/5] 工作区差量同步与纯净模板重渲染 ===".to_string(),
            );

            if proj.build_type == "debug" && use_custom_signing {
                push_log(
                    "info",
                    format!(
                        "  Debug 构建已自动复用项目正式签名证书（Alias: {}），保证与 DCloud AppKey 绑定的 SHA1 一致",
                        proj.signing.key_alias
                    ),
                );
            }

            let all_recipes = recipe_service::list_recipes(&state)?;
            let ws_clone = workspace_dir.clone();
            let proj_clone = proj.clone();
            let settings_clone = settings.clone();
            let sdk_clone = sdk.clone();
            let log_tx_stage2 = log_tx.clone();
            tokio::task::spawn_blocking(move || {
                workspace::sync_and_render_workspace(
                    &ws_clone,
                    &proj_clone,
                    &settings_clone,
                    &sdk_clone,
                    &all_recipes,
                    &uts_detected,
                    use_custom_signing,
                    |lvl, msg| {
                        let _ = log_tx_stage2.send(BuildLogEntry {
                            ts: Local::now().format("%H:%M:%S%.3f").to_string(),
                            level: lvl.to_string(),
                            text: msg,
                        });
                    },
                )
            })
            .await
            .map_err(|e| AppError::coded("PIPELINE_JOIN_ERR", e.to_string(), None, None))??;
        }

        if cancel_token.is_cancelled() {
            return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
        }

        // ========== Stage 3: 图标与启动图处理（已在 Stage 1 期间并行完成，此处汇合结果并输出日志） ==========
        set_stage(2, "图标与资源处理", 55);
        push_log("stage", "=== [Stage 3/5] 图标与启动图多密度切图 ===".to_string());
        let icon_logs = icon_handle
            .await
            .map_err(|e| AppError::coded("PIPELINE_JOIN_ERR", e.to_string(), None, None))??;
        for (lvl, msg) in icon_logs {
            push_log(&lvl, msg);
        }

        if cancel_token.is_cancelled() {
            return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
        }

        // ========== Stage 4: Gradle 编译与签名（实时解析 Task 里程碑推进进度） ==========
        set_stage(3, "Gradle 编译签名", 70);
        push_log("stage", "=== [Stage 4/5] Gradle 编译与签名 ===".to_string());

        let task_name = if proj.build_type == "debug" {
            "assembleDebug"
        } else {
            "assembleRelease"
        };

        let first_gradle_res = gradle_runner::run_gradle_build(
            &workspace_dir,
            task_name,
            &runtime_envs,
            signing_secret.as_ref(),
            settings.redact_logs,
            cancel_token.clone(),
            child_pid.clone(),
            |lvl, msg| push_log(lvl, msg),
            |pct, sub_stage| set_stage(3, sub_stage, pct),
        )
        .await;

        if let Err(ref err) = first_gradle_res {
            if err.to_payload().code == "GRADLE_DIR_LOCKED"
                && !cancel_token.is_cancelled()
                && !state.has_other_running_build(&proj.id)
            {
                push_log(
                    "warn",
                    "  检测到构建输出目录被残留 Gradle/Kotlin 守护进程锁定，正在自动停止旧守护进程并重试编译（1/1）...".to_string(),
                );
                let ws_cleanup = workspace_dir.clone();
                let gradle_home_cleanup = settings.gradle_user_home_dir();
                let java_home_cleanup = runtime_envs.get("JAVA_HOME").map(PathBuf::from);
                let _ = tokio::task::spawn_blocking(move || {
                    let pref_ver = parse_gradle_version_from_wrapper_props(&ws_cleanup);
                    stop_gradle_daemons_sync(
                        &ws_cleanup,
                        &gradle_home_cleanup,
                        java_home_cleanup.as_deref(),
                        pref_ver.as_deref(),
                    );
                    let _ = kill_owned_gradle_kotlin_daemons_sync(
                        &gradle_home_cleanup,
                        Some(&ws_cleanup),
                    );
                })
                .await;

                tokio::time::sleep(Duration::from_millis(600)).await;
                if cancel_token.is_cancelled() {
                    return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
                }

                set_stage(3, "Gradle 编译签名", 70);
                gradle_runner::run_gradle_build(
                    &workspace_dir,
                    task_name,
                    &runtime_envs,
                    signing_secret.as_ref(),
                    settings.redact_logs,
                    cancel_token.clone(),
                    child_pid.clone(),
                    |lvl, msg| push_log(lvl, msg),
                    |pct, sub_stage| set_stage(3, sub_stage, pct),
                )
                .await?;
            } else {
                first_gradle_res?;
            }
        }

        // ========== Stage 5: 产物归档交付 ==========
        set_stage(4, "产物归档交付", 95);
        push_log("stage", "=== [Stage 5/5] 产物规范命名与归档 ===".to_string());
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let ws_clone = workspace_dir.clone();
        let proj_clone = proj.clone();
        let settings_clone = settings.clone();
        let artifact = tokio::task::spawn_blocking(move || {
            archiver::archive_apk(&ws_clone, &proj_clone, &settings_clone, elapsed_ms)
        })
        .await
        .map_err(|e| AppError::coded("PIPELINE_JOIN_ERR", e.to_string(), None, None))??;
        push_log(
            "success",
            format!("  打包成功！产物已归档至: {}", artifact.full_path),
        );

        Ok(artifact)
    }
    .await;

    let final_snapshot = match res {
        Ok(artifact) => {
            let duration_str = format!("{:.1}s", artifact.duration_ms as f64 / 1000.0);
            let hist_item = BuildHistoryItem {
                id: build_id.clone(),
                project_id: proj.id.clone(),
                project_name: proj.display_name.clone(),
                version: artifact.version.clone(),
                build_type: proj.build_type.clone(),
                status: "success".to_string(),
                duration: duration_str,
                size: artifact.size_human.clone(),
                time: artifact.finished_at.clone(),
                apk_path: artifact.full_path.clone(),
            };
            let _ = append_history(&state, hist_item);

            // 从磁盘重新读取最新项目配置再回写 last_build_*，避免覆盖用户在构建期间修改的配置
            if let Ok(mut latest_proj) = project_service::get_project(&state, &proj.id) {
                latest_proj.last_build_at = Some(artifact.finished_at.clone());
                latest_proj.last_build_status = Some("success".to_string());
                latest_proj.last_apk_path = Some(artifact.full_path.clone());
                let _ = project_service::save_project(&state, latest_proj);
            }

            if settings.auto_reveal_after_build {
                let _ = reveal_in_explorer(std::path::Path::new(&artifact.full_path));
            }

            // 先关闭日志发送通道并等待最后一批日志全部刷出
            drop(push_log);
            drop(log_tx);
            let _ = flush_handle.await;

            let mut guard = state.builds.lock().unwrap();
            if let Some(t) = guard.get_mut(&build_id) {
                t.snapshot.status = "success".to_string();
                t.snapshot.progress = 100;
                t.snapshot.result_apk = Some(artifact);
                t.snapshot.clone()
            } else {
                BuildStatusSnapshot {
                    build_id: build_id.clone(),
                    project_id: proj.id.clone(),
                    project_name: proj.display_name.clone(),
                    status: "success".to_string(),
                    stage_index: 4,
                    stage_name: "产物归档交付".to_string(),
                    progress: 100,
                    result_apk: Some(artifact),
                    diagnosis: None,
                    total_log_lines: 0,
                    trigger_source: Some(trigger_source.clone()),
                }
            }
        }
        Err(err) => {
            let payload = err.to_payload();
            let is_cancelled = payload.code == "BUILD_CANCELLED";
            push_log(
                if is_cancelled { "warn" } else { "error" },
                format!("[{}] {}", payload.code, payload.message),
            );

            drop(push_log);
            drop(log_tx);
            let _ = flush_handle.await;

            let diag = if is_cancelled {
                None
            } else {
                Some(BuildDiagnosis {
                    title: payload.message,
                    reason: payload
                        .details
                        .unwrap_or_else(|| "请展开终端日志查看详细报错堆栈。".to_string()),
                    suggestion: payload
                        .hint
                        .unwrap_or_else(|| "请检查环境配置与项目参数后重试。".to_string()),
                })
            };

            let mut guard = state.builds.lock().unwrap();
            if let Some(t) = guard.get_mut(&build_id) {
                t.snapshot.status = if is_cancelled {
                    "cancelled".to_string()
                } else {
                    "failed".to_string()
                };
                t.snapshot.diagnosis = diag;
                t.snapshot.clone()
            } else {
                BuildStatusSnapshot {
                    build_id: build_id.clone(),
                    project_id: proj.id.clone(),
                    project_name: proj.display_name.clone(),
                    status: if is_cancelled {
                        "cancelled".to_string()
                    } else {
                        "failed".to_string()
                    },
                    stage_index: 0,
                    stage_name: "构建异常".to_string(),
                    progress: 0,
                    result_apk: None,
                    diagnosis: diag,
                    total_log_lines: 0,
                    trigger_source: Some(trigger_source.clone()),
                }
            }
        }
    };

    state.prune_finished_builds();

    let _ = state.app_handle.emit(
        "build:finished",
        BuildFinishedEvent {
            snapshot: final_snapshot,
        },
    );
}

pub async fn cancel_build(state: &AppState, build_id: Option<&str>) -> AppResult<()> {
    let target_id = match build_id {
        Some(id) => id.to_string(),
        None => state
            .latest_build_id
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::not_found("当前没有运行中的构建任务"))?,
    };

    let pid_to_kill = {
        let guard = state.builds.lock().unwrap();
        let task = guard
            .get(&target_id)
            .ok_or_else(|| AppError::not_found(format!("未找到构建任务: {target_id}")))?;
        task.cancel_token.cancel();
        let pid = *task.child_pid.lock().unwrap();
        pid
    };

    if let Some(pid) = pid_to_kill {
        kill_process_tree(pid).await;
    }
    Ok(())
}

pub fn get_build_status(
    state: &AppState,
    build_id: Option<&str>,
) -> AppResult<Option<BuildStatusSnapshot>> {
    let id = match build_id {
        Some(v) => v.to_string(),
        None => match state.latest_build_id.lock().unwrap().clone() {
            Some(v) => v,
            None => return Ok(None),
        },
    };
    let guard = state.builds.lock().unwrap();
    Ok(guard.get(&id).map(|t| t.snapshot.clone()))
}

/// 列出内存中所有活跃与最近的构建任务快照（按创建时间倒序，用于并行构建恢复）
pub fn list_build_snapshots(state: &AppState) -> AppResult<Vec<BuildStatusSnapshot>> {
    let guard = state.builds.lock().unwrap();
    let mut list: Vec<(u64, BuildStatusSnapshot)> = guard
        .values()
        .map(|t| (t.created_at_ms, t.snapshot.clone()))
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(list.into_iter().map(|(_, s)| s).collect())
}

pub fn read_build_logs(
    state: &AppState,
    build_id: Option<&str>,
    offset: usize,
    limit: usize,
    level_filter: Option<&str>,
) -> AppResult<BuildLogsPage> {
    let id = match build_id {
        Some(v) => v.to_string(),
        None => state
            .latest_build_id
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AppError::not_found("暂无构建日志"))?,
    };

    let guard = state.builds.lock().unwrap();
    let task = guard
        .get(&id)
        .ok_or_else(|| AppError::not_found(format!("未找到构建任务: {id}")))?;

    let cap = limit.clamp(1, 500);
    let mut total: usize = 0;
    let mut entries = Vec::with_capacity(cap.min(task.logs.len()));

    // 单次遍历计数 + 仅克隆当前页所需条目，彻底避免全量日志克隆
    for e in task.logs.iter() {
        let matched = match level_filter {
            Some("error") => e.level == "error" || e.level == "warn",
            Some("stage") => e.level == "stage" || e.level == "success",
            _ => true,
        };
        if !matched {
            continue;
        }
        if total >= offset && entries.len() < cap {
            entries.push(e.clone());
        }
        total += 1;
    }

    Ok(BuildLogsPage {
        build_id: id,
        offset,
        total,
        entries,
    })
}

fn history_file_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn history_file_path(state: &AppState) -> PathBuf {
    state.get_settings().data_root_path().join("history.json")
}

fn append_history(state: &AppState, item: BuildHistoryItem) -> AppResult<()> {
    let _lock = history_file_lock().lock().unwrap();
    let path = history_file_path(state);
    let mut items: Vec<BuildHistoryItem> = if path.exists() {
        read_json_file(&path).unwrap_or_default()
    } else {
        Vec::new()
    };
    items.insert(0, item);
    items.truncate(100);
    write_json_file(&path, &items)
}

pub fn get_history(state: &AppState, project_id: Option<&str>) -> AppResult<Vec<BuildHistoryItem>> {
    let _lock = history_file_lock().lock().unwrap();
    let path = history_file_path(state);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let items: Vec<BuildHistoryItem> = read_json_file(&path).unwrap_or_default();
    if let Some(pid) = project_id {
        Ok(items.into_iter().filter(|i| i.project_id == pid).collect())
    } else {
        Ok(items)
    }
}

fn normalize_apk_path_key(raw: &str) -> String {
    raw.trim().replace('\\', "/").to_lowercase()
}

fn delete_history_at_path(
    history_path: &Path,
    ids: &[String],
    delete_files: bool,
) -> AppResult<DeleteHistoryResult> {
    if ids.is_empty() {
        return Ok(DeleteHistoryResult {
            deleted_records: 0,
            deleted_files: 0,
            missing_files: 0,
            failed_files: Vec::new(),
        });
    }

    let (removed, remaining) = {
        let _lock = history_file_lock().lock().unwrap();
        if !history_path.exists() {
            return Ok(DeleteHistoryResult {
                deleted_records: 0,
                deleted_files: 0,
                missing_files: 0,
                failed_files: Vec::new(),
            });
        }
        let items: Vec<BuildHistoryItem> = read_json_file(history_path).unwrap_or_default();
        let id_set: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
        let mut removed = Vec::new();
        let mut remaining = Vec::with_capacity(items.len());
        for item in items {
            if id_set.contains(item.id.as_str()) {
                removed.push(item);
            } else {
                remaining.push(item);
            }
        }
        if removed.is_empty() {
            return Ok(DeleteHistoryResult {
                deleted_records: 0,
                deleted_files: 0,
                missing_files: 0,
                failed_files: Vec::new(),
            });
        }
        write_json_file(history_path, &remaining)?;
        (removed, remaining)
    };

    let mut result = DeleteHistoryResult {
        deleted_records: removed.len(),
        deleted_files: 0,
        missing_files: 0,
        failed_files: Vec::new(),
    };

    if delete_files {
        let remaining_paths: HashSet<String> = remaining
            .iter()
            .filter_map(|item| {
                let trimmed = item.apk_path.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(normalize_apk_path_key(trimmed))
                }
            })
            .collect();

        let mut seen_paths = HashSet::new();
        for item in removed {
            let trimmed = item.apk_path.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = normalize_apk_path_key(trimmed);
            if !seen_paths.insert(key.clone()) || remaining_paths.contains(&key) {
                continue;
            }

            let target = Path::new(trimmed);
            let file_name = target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(trimmed)
                .to_string();
            let is_apk = target
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"));
            if !is_apk {
                result
                    .failed_files
                    .push(format!("{file_name} (安全限制：仅允许删除 .apk 文件)"));
                continue;
            }

            if !target.exists() {
                result.missing_files += 1;
                continue;
            }
            if !target.is_file() {
                result
                    .failed_files
                    .push(format!("{file_name} (目标不是文件)"));
                continue;
            }
            match std::fs::remove_file(target) {
                Ok(_) => result.deleted_files += 1,
                Err(err) => result.failed_files.push(format!("{file_name} ({err})")),
            }
        }
    }

    Ok(result)
}

pub fn delete_history_items(
    state: &AppState,
    ids: &[String],
    delete_files: bool,
) -> AppResult<DeleteHistoryResult> {
    let history_path = history_file_path(state);
    let res = delete_history_at_path(&history_path, ids, delete_files)?;
    if res.deleted_records > 0 {
        state.emit_state_synced("history", None);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample_item(id: &str, apk_path: &Path) -> BuildHistoryItem {
        BuildHistoryItem {
            id: id.to_string(),
            project_id: "proj-1".to_string(),
            project_name: "demo".to_string(),
            version: "v1.0.0".to_string(),
            build_type: "release".to_string(),
            status: "success".to_string(),
            duration: "10.0s".to_string(),
            size: "10 MB".to_string(),
            time: "2026-12-07 14:00".to_string(),
            apk_path: apk_path.to_string_lossy().to_string(),
        }
    }

    #[test]
    fn test_delete_history_records_only_keeps_apk_files() {
        let dir = std::env::temp_dir().join(format!("apk_hist_test_1_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let hist_path = dir.join("history.json");
        let apk1 = dir.join("app_1.apk");
        let apk2 = dir.join("app_2.apk");
        fs::write(&apk1, b"apk1").unwrap();
        fs::write(&apk2, b"apk2").unwrap();

        let items = vec![sample_item("h1", &apk1), sample_item("h2", &apk2)];
        write_json_file(&hist_path, &items).unwrap();

        let res = delete_history_at_path(&hist_path, &["h1".to_string()], false).unwrap();
        assert_eq!(res.deleted_records, 1);
        assert_eq!(res.deleted_files, 0);
        assert!(apk1.exists());
        assert!(apk2.exists());

        let left: Vec<BuildHistoryItem> = read_json_file(&hist_path).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "h2");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_delete_history_and_apk_files_handles_missing_and_shared_and_non_apk() {
        let dir = std::env::temp_dir().join(format!("apk_hist_test_2_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let hist_path = dir.join("history.json");
        let apk_del = dir.join("del.apk");
        let apk_shared = dir.join("shared.apk");
        let apk_missing = dir.join("missing.apk");
        let non_apk = dir.join("notes.txt");
        fs::write(&apk_del, b"del").unwrap();
        fs::write(&apk_shared, b"shared").unwrap();
        fs::write(&non_apk, b"keep-txt").unwrap();

        let items = vec![
            sample_item("h_del", &apk_del),
            sample_item("h_shared_del", &apk_shared),
            sample_item("h_shared_keep", &apk_shared),
            sample_item("h_missing", &apk_missing),
            sample_item("h_non_apk", &non_apk),
        ];
        write_json_file(&hist_path, &items).unwrap();

        let ids = vec![
            "h_del".to_string(),
            "h_shared_del".to_string(),
            "h_missing".to_string(),
            "h_non_apk".to_string(),
        ];
        let res = delete_history_at_path(&hist_path, &ids, true).unwrap();
        assert_eq!(res.deleted_records, 4);
        assert_eq!(res.deleted_files, 1);
        assert_eq!(res.missing_files, 1);
        assert_eq!(res.failed_files.len(), 1);
        assert!(!apk_del.exists());
        assert!(apk_shared.exists());
        assert!(non_apk.exists());

        let left: Vec<BuildHistoryItem> = read_json_file(&hist_path).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "h_shared_keep");

        let _ = fs::remove_dir_all(&dir);
    }
}
