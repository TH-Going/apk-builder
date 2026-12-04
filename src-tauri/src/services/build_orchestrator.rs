use crate::core::{
    archiver, dcloud_sdk, gradle_runner, icon_processor, keytool, mise, resource_loader,
    uniappx_builder, workspace,
};
use crate::error::{AppError, AppResult};
use crate::models::build::{
    BuildDiagnosis, BuildHistoryItem, BuildLogEntry, BuildLogsPage, BuildStatusSnapshot,
    PreflightCheckItem, PreflightReport,
};
use crate::models::project::ResourceSource;
use crate::services::{project_service, recipe_service};
use crate::state::{ActiveBuildTask, AppState};
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use crate::utils::process::{kill_process_tree, reveal_in_explorer};
use chrono::Local;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildStageEvent {
    build_id: String,
    stage_index: i32,
    stage_name: String,
    progress: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildLogEvent {
    build_id: String,
    entry: BuildLogEntry,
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

/// 启动异步 5 阶段离线打包流水线
pub fn start_build(state: &AppState, project_id: &str) -> AppResult<BuildStatusSnapshot> {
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
    };

    let cancel_token = CancellationToken::new();
    let child_pid = Arc::new(Mutex::new(None));

    {
        let mut guard = state.builds.lock().unwrap();
        guard.insert(
            build_id.clone(),
            ActiveBuildTask {
                snapshot: initial_snapshot.clone(),
                logs: Vec::new(),
                cancel_token: cancel_token.clone(),
                child_pid: child_pid.clone(),
            },
        );
        *state.latest_build_id.lock().unwrap() = Some(build_id.clone());
    }

    let state_bg = state.clone();
    let build_id_bg = build_id.clone();
    tauri::async_runtime::spawn(async move {
        execute_pipeline(state_bg, build_id_bg, proj, cancel_token, child_pid).await;
    });

    Ok(initial_snapshot)
}

async fn execute_pipeline(
    state: AppState,
    build_id: String,
    mut proj: crate::models::project::ProjectConfig,
    cancel_token: CancellationToken,
    child_pid: Arc<Mutex<Option<u32>>>,
) {
    let started = Instant::now();
    let settings = state.get_settings();

    let push_log = |level: &str, text: String| {
        let entry = BuildLogEntry {
            ts: Local::now().format("%H:%M:%S%.3f").to_string(),
            level: level.to_string(),
            text,
        };
        if let Some(task) = state.builds.lock().unwrap().get_mut(&build_id) {
            task.logs.push(entry.clone());
            task.snapshot.total_log_lines = task.logs.len();
        }
        let _ = state.app_handle.emit(
            "build:log",
            BuildLogEvent {
                build_id: build_id.clone(),
                entry,
            },
        );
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

        // 蒸汽模式（AGP 9 / Gradle 9）强制使用 JDK 21，避免旧配置残留 temurin-17 导致 class file 65.0 报错
        let effective_java = if sdk.sdk_kind == "uniappx_vapor" {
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

        if is_uniappx_pipeline {
            let prepared_ux = uniappx_builder::prepare_uniappx_resources(
                &proj,
                &settings,
                &sdk,
                &workspace_dir,
                &runtime_envs,
                |lvl, msg| push_log(lvl, msg),
            )
            .await?;

            // ========== Stage 2: uni-app x 工作区同步与模板重渲染 ==========
            set_stage(1, "模板重渲染", 35);
            push_log(
                "stage",
                "=== [Stage 2/5] uni-app x 工作区差量同步与 Gradle/Manifest 重渲染 ===".to_string(),
            );
            uniappx_builder::sync_and_render_uniappx_workspace(
                &workspace_dir,
                &proj,
                &settings,
                &sdk,
                &prepared_ux,
                use_custom_signing,
                |lvl, msg| push_log(lvl, msg),
            )?;
        } else {
            let target_apps_dir = workspace_dir
                .join("app")
                .join("src")
                .join("main")
                .join("assets")
                .join("apps");
            let sdk_version = dcloud_sdk::extract_sdk_version(&sdk);
            let uts_detected = resource_loader::prepare_app_resources(
                &proj,
                &settings,
                &runtime_envs,
                &target_apps_dir,
                sdk_version.as_deref(),
                |lvl, msg| push_log(lvl, msg),
            )
            .await?;

            // ========== Stage 2: 工作区同步与纯净模板重渲染 ==========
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
            workspace::sync_and_render_workspace(
                &workspace_dir,
                &proj,
                &settings,
                &sdk,
                &all_recipes,
                &uts_detected,
                use_custom_signing,
                |lvl, msg| push_log(lvl, msg),
            )?;
        }

        if cancel_token.is_cancelled() {
            return Err(AppError::coded("BUILD_CANCELLED", "构建已中止", None, None));
        }

        // ========== Stage 3: 图标与启动图处理 ==========
        set_stage(2, "图标与资源处理", 55);
        push_log("stage", "=== [Stage 3/5] 图标与启动图多密度切图 ===".to_string());
        let res_dir = workspace_dir.join("app").join("src").join("main").join("res");
        icon_processor::process_icons(&proj.icons, &res_dir, |lvl, msg| push_log(lvl, msg))?;

        // ========== Stage 4: Gradle 编译与签名 ==========
        set_stage(3, "Gradle 编译签名", 70);
        push_log("stage", "=== [Stage 4/5] Gradle 编译与签名 ===".to_string());

        let task_name = if proj.build_type == "debug" {
            "assembleDebug"
        } else {
            "assembleRelease"
        };

        gradle_runner::run_gradle_build(
            &workspace_dir,
            task_name,
            &runtime_envs,
            signing_secret.as_ref(),
            settings.redact_logs,
            cancel_token.clone(),
            child_pid.clone(),
            |lvl, msg| push_log(lvl, msg),
        )
        .await?;

        // ========== Stage 5: 产物归档交付 ==========
        set_stage(4, "产物归档交付", 95);
        push_log("stage", "=== [Stage 5/5] 产物规范命名与归档 ===".to_string());
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let artifact = archiver::archive_apk(&workspace_dir, &proj, &settings, elapsed_ms)?;
        push_log(
            "success",
            format!("  打包成功！产物已归档至: {}", artifact.full_path),
        );

        Ok(artifact)
    }
    .await;

    let final_snapshot = match res {
        Ok(artifact) => {
            // 更新项目历史与自动递增 versionCode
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

            proj.last_build_at = Some(artifact.finished_at.clone());
            proj.last_build_status = Some("success".to_string());
            proj.last_apk_path = Some(artifact.full_path.clone());
            let _ = project_service::save_project(&state, proj);

            if settings.auto_reveal_after_build {
                let _ = reveal_in_explorer(std::path::Path::new(&artifact.full_path));
            }

            let mut guard = state.builds.lock().unwrap();
            let snap = if let Some(t) = guard.get_mut(&build_id) {
                t.snapshot.status = "success".to_string();
                t.snapshot.progress = 100;
                t.snapshot.result_apk = Some(artifact);
                t.snapshot.clone()
            } else {
                BuildStatusSnapshot {
                    build_id: build_id.clone(),
                    project_id: String::new(),
                    project_name: String::new(),
                    status: "success".to_string(),
                    stage_index: 4,
                    stage_name: "产物归档交付".to_string(),
                    progress: 100,
                    result_apk: Some(artifact),
                    diagnosis: None,
                    total_log_lines: 0,
                }
            };
            snap
        }
        Err(err) => {
            let payload = err.to_payload();
            let is_cancelled = payload.code == "BUILD_CANCELLED";
            push_log(
                if is_cancelled { "warn" } else { "error" },
                format!("[{}] {}", payload.code, payload.message),
            );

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
            let snap = if let Some(t) = guard.get_mut(&build_id) {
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
                }
            };
            snap
        }
    };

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

    let filtered: Vec<BuildLogEntry> = task
        .logs
        .iter()
        .filter(|e| match level_filter {
            Some("error") => e.level == "error" || e.level == "warn",
            Some("stage") => e.level == "stage" || e.level == "success",
            _ => true,
        })
        .cloned()
        .collect();

    let total = filtered.len();
    let cap = limit.clamp(1, 500);
    let entries = filtered.into_iter().skip(offset).take(cap).collect();

    Ok(BuildLogsPage {
        build_id: id,
        offset,
        total,
        entries,
    })
}

fn history_file_path(state: &AppState) -> PathBuf {
    state.get_settings().data_root_path().join("history.json")
}

fn append_history(state: &AppState, item: BuildHistoryItem) -> AppResult<()> {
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
