use crate::core::dcloud_sdk::{is_runtime_version_aligned, parse_hbx_compiler_version};
use crate::error::{AppError, AppResult};
use crate::models::project::{
    EnabledRecipeState, ManifestAndroidConfig, NativePluginItem, ProjectConfig, ResourceSource,
    ScannedProjectDraft,
};
use crate::models::settings::GlobalSettings;
use crate::utils::paths::{
    compute_source_tree_fingerprint, ensure_dir, parse_jsonc_str, sync_dir_incremental,
    write_if_changed,
};
use crate::utils::process::{new_hidden_command, run_streaming_command};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tokio_util::sync::CancellationToken;
use walkdir::WalkDir;

/// 打包前探测到的前端编译器版本信息
#[derive(Debug, Clone)]
pub struct CompilerVersionProbe {
    /// 识别出的 HBuilderX / CLI 编译主次版本号（如 "4.57"、"5.23"）
    pub compiler_version: Option<String>,
    /// 来源说明（如 "项目 package.json (@dcloudio/vite-plugin-uni)"、"独立托管无头编译器"、"导出资源 www/manifest.json"）
    pub source: String,
    /// 前端 manifest.json 中是否已配置 ignoreVersion: true
    pub manifest_ignore_version: bool,
}

fn read_jsonc_file(path: &Path) -> Option<Value> {
    if !path.exists() {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    parse_jsonc_str(&text).ok()
}

fn read_manifest_ignore_version(manifest: &Value) -> bool {
    manifest
        .pointer("/app-plus/compatible/ignoreVersion")
        .or_else(|| manifest.pointer("/plus/compatible/ignoreVersion"))
        .or_else(|| manifest.pointer("/compatible/ignoreVersion"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn read_www_compiler_version(manifest: &Value) -> Option<String> {
    let raw = manifest
        .pointer("/uni-app-x/compilerVersion")
        .or_else(|| manifest.pointer("/plus/uni-app/compilerVersion"))
        .or_else(|| manifest.pointer("/uni-app/compilerVersion"))
        .or_else(|| manifest.get("compilerVersion"))
        .and_then(|v| v.as_str())?;
    parse_hbx_compiler_version(raw).or_else(|| Some(raw.trim().to_string()))
}

fn probe_dcloud_pkg_dir_version(dir: &Path) -> Option<String> {
    // 1. 优先读取实际安装的 node_modules/@dcloudio/uni-cli-shared 或 vite-plugin-uni
    for pkg_name in ["uni-cli-shared", "vite-plugin-uni", "uni-app"] {
        let nm_pkg = dir
            .join("node_modules")
            .join("@dcloudio")
            .join(pkg_name)
            .join("package.json");
        if let Some(v) = read_jsonc_file(&nm_pkg) {
            if let Some(cv) = v.pointer("/uni-app/compilerVersion").and_then(|x| x.as_str()) {
                if let Some(parsed) = parse_hbx_compiler_version(cv) {
                    return Some(parsed);
                }
            }
            if let Some(ver) = v.get("version").and_then(|x| x.as_str()) {
                if let Some(parsed) = parse_hbx_compiler_version(ver) {
                    return Some(parsed);
                }
            }
        }
    }

    // 2. 回退读取 package.json 声明的依赖版本
    if let Some(pkg) = read_jsonc_file(&dir.join("package.json")) {
        for section in ["dependencies", "devDependencies"] {
            for dep in ["@dcloudio/vite-plugin-uni", "@dcloudio/uni-app", "@dcloudio/uni-app-plus"] {
                if let Some(ver) = pkg.pointer(&format!("/{section}/{dep}")).and_then(|x| x.as_str()) {
                    if let Some(parsed) = parse_hbx_compiler_version(ver) {
                        return Some(parsed);
                    }
                }
            }
        }
    }
    None
}

fn probe_source_manifest_ignore_version(project_dir: &Path) -> bool {
    for rel in ["src/manifest.json", "manifest.json"] {
        if let Some(m) = read_jsonc_file(&project_dir.join(rel)) {
            if read_manifest_ignore_version(&m) {
                return true;
            }
        }
    }
    false
}

/// 预检阶段探测当前项目所使用的前端编译器版本及 manifest.json 的 ignoreVersion 状态
pub fn probe_compiler_version(
    project: &ProjectConfig,
    settings: &GlobalSettings,
) -> CompilerVersionProbe {
    let probe_headless = |src_ignore: bool| -> Option<CompilerVersionProbe> {
        let compiler = crate::core::uni_compiler::resolve_headless_compiler(settings, None)?;
        let ver = compiler
            .hx_app_root
            .as_ref()
            .and_then(|hx| {
                read_jsonc_file(&hx.join("package.json"))
                    .and_then(|v| v.get("version").and_then(|x| x.as_str()).map(|s| s.to_string()))
                    .and_then(|s| parse_hbx_compiler_version(&s))
            })
            .or_else(|| probe_dcloud_pkg_dir_version(&compiler.compiler_dir));
        Some(CompilerVersionProbe {
            compiler_version: ver,
            source: compiler.source_label,
            manifest_ignore_version: src_ignore,
        })
    };

    match &project.resource_source {
        ResourceSource::ExportedDir { path } => {
            let p = PathBuf::from(path);
            if let Ok(www) = resolve_exported_www_dir(&p, &project.app_id) {
                if let Some(m) = read_jsonc_file(&www.join("manifest.json")) {
                    return CompilerVersionProbe {
                        compiler_version: read_www_compiler_version(&m),
                        source: "已导出资源 www/manifest.json".to_string(),
                        manifest_ignore_version: read_manifest_ignore_version(&m),
                    };
                }
            }
            CompilerVersionProbe {
                compiler_version: None,
                source: "已导出资源目录（未找到 manifest.json）".to_string(),
                manifest_ignore_version: false,
            }
        }
        ResourceSource::CliViteProject {
            project_dir,
            build_script,
            ..
        } => {
            let pdir = PathBuf::from(project_dir);
            let src_ignore = probe_source_manifest_ignore_version(&pdir);
            let has_script = read_jsonc_file(&pdir.join("package.json"))
                .and_then(|v| v.pointer(&format!("/scripts/{build_script}")).cloned())
                .is_some();
            if has_script {
                CompilerVersionProbe {
                    compiler_version: probe_dcloud_pkg_dir_version(&pdir),
                    source: "项目 CLI 依赖 (@dcloudio/*)".to_string(),
                    manifest_ignore_version: src_ignore,
                }
            } else if let Some(h) = probe_headless(src_ignore) {
                h
            } else {
                CompilerVersionProbe {
                    compiler_version: probe_dcloud_pkg_dir_version(&pdir),
                    source: "项目 CLI 目录".to_string(),
                    manifest_ignore_version: src_ignore,
                }
            }
        }
        ResourceSource::HBuilderXProject { project_dir, .. } => {
            let pdir = PathBuf::from(project_dir);
            let src_ignore = probe_source_manifest_ignore_version(&pdir);
            if let Some(h) = probe_headless(src_ignore) {
                return h;
            }
            let fallback = pdir.join("unpackage").join("resources");
            if let Ok(www) = resolve_exported_www_dir(&fallback, &project.app_id) {
                if let Some(m) = read_jsonc_file(&www.join("manifest.json")) {
                    return CompilerVersionProbe {
                        compiler_version: read_www_compiler_version(&m),
                        source: "unpackage/resources 已有导出资源".to_string(),
                        manifest_ignore_version: src_ignore || read_manifest_ignore_version(&m),
                    };
                }
            }
            CompilerVersionProbe {
                compiler_version: None,
                source: "HBuilderX 项目源码（尚未就绪无头编译器）".to_string(),
                manifest_ignore_version: src_ignore,
            }
        }
    }
}

/// 扫描本地 uni-app 目录，自动识别工程类型并提取已有配置（新建项目核心逻辑）
pub fn scan_project_directory(dir: &Path) -> AppResult<ScannedProjectDraft> {
    if !dir.exists() || !dir.is_dir() {
        return Err(AppError::invalid_input(
            format!("目录不存在: {}", dir.display()),
            Some("请选择有效的本地项目目录或导出的 App 资源目录。".to_string()),
        ));
    }

    let folder_name = dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未命名项目".to_string());

    // 遍历目录（跳过 node_modules / .git / dist 等无关大目录）
    let mut valid_rel_paths: Vec<(String, PathBuf)> = Vec::new();
    let walker = WalkDir::new(dir).max_depth(6).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy();
        !matches!(
            name.as_ref(),
            "node_modules" | ".git" | ".hbuilderx" | ".gradle" | "target" | "build"
        )
    });

    for entry in walker.flatten() {
        if entry.file_type().is_file() {
            if let Ok(rel) = entry.path().strip_prefix(dir) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                valid_rel_paths.push((rel_str, entry.path().to_path_buf()));
            }
        }
    }

    let find_rel = |target: &str| -> Option<PathBuf> {
        valid_rel_paths
            .iter()
            .find(|(r, _)| r.eq_ignore_ascii_case(target))
            .map(|(_, p)| p.clone())
    };

    // 1. 解析 package.json / 锁文件
    let pkg_json = find_rel("package.json")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| parse_jsonc_str(&s).ok());

    let package_manager = if find_rel("pnpm-lock.yaml").is_some() {
        "pnpm".to_string()
    } else if find_rel("yarn.lock").is_some() {
        "yarn".to_string()
    } else {
        "npm".to_string()
    };

    let build_script = pkg_json
        .as_ref()
        .and_then(|v| v.get("scripts"))
        .and_then(|s| s.as_object())
        .and_then(|scripts| {
            if scripts.contains_key("build:app") {
                Some("build:app".to_string())
            } else if scripts.contains_key("build:app-plus") {
                Some("build:app-plus".to_string())
            } else {
                scripts
                    .iter()
                    .find(|(k, v)| k.contains("build") && v.as_str().unwrap_or("").contains("app"))
                    .map(|(k, _)| k.clone())
            }
        })
        .unwrap_or_else(|| "build:app".to_string());

    let mut node_version = Some("20.18.0".to_string());
    if let Some(nvmrc) = find_rel(".nvmrc").and_then(|p| std::fs::read_to_string(p).ok()) {
        let trimmed = nvmrc.trim().trim_start_matches('v');
        if trimmed.starts_with("18") {
            node_version = Some("18.20.4".to_string());
        }
    } else if let Some(eng) = pkg_json
        .as_ref()
        .and_then(|v| v.pointer("/engines/node"))
        .and_then(|v| v.as_str())
    {
        if eng.contains("18") {
            node_version = Some("18.20.4".to_string());
        }
    }

    // 2. 定位 manifest.json
    let mut manifest_rel: Option<String> = None;
    let mut manifest_abs: Option<PathBuf> = None;
    for cand in ["src/manifest.json", "manifest.json", "www/manifest.json"] {
        if let Some(p) = find_rel(cand) {
            manifest_rel = Some(cand.to_string());
            manifest_abs = Some(p);
            break;
        }
    }
    if manifest_abs.is_none() {
        if let Some((r, p)) = valid_rel_paths.iter().find(|(r, _)| {
            let lower = r.to_lowercase();
            lower.ends_with("/www/manifest.json") && lower.contains("__uni__")
        }) {
            manifest_rel = Some(r.clone());
            manifest_abs = Some(p.clone());
        }
    }

    let manifest = manifest_abs
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| parse_jsonc_str(&s).ok());

    // 3. 判断工程类型
    let resource_type = if manifest_rel
        .as_deref()
        .map(|r| r.ends_with("www/manifest.json"))
        .unwrap_or(false)
    {
        "ExportedDir"
    } else if pkg_json.is_some()
        && (find_rel("vite.config.ts").is_some()
            || find_rel("vite.config.js").is_some()
            || manifest_rel.as_deref() == Some("src/manifest.json")
            || pkg_json
                .as_ref()
                .map(|v| v.to_string().contains("@dcloudio"))
                .unwrap_or(false))
    {
        "CliViteProject"
    } else if manifest_abs.is_none() && pkg_json.is_some() {
        "CliViteProject"
    } else {
        "HBuilderXProject"
    };

    // 4. 提取基础元数据与 Android 选项
    let raw_app_id = manifest
        .as_ref()
        .and_then(|m| {
            m.get("appid")
                .or_else(|| m.get("id"))
                .and_then(|v| v.as_str())
        })
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let app_id = raw_app_id.unwrap_or("__UNI__NEW0001").to_string();

    let app_name = manifest
        .as_ref()
        .and_then(|m| m.get("name").and_then(|v| v.as_str()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&folder_name)
        .to_string();

    let version_name = manifest
        .as_ref()
        .and_then(|m| {
            m.get("versionName")
                .or_else(|| m.pointer("/version/name"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| {
            pkg_json
                .as_ref()
                .and_then(|p| p.get("version").and_then(|v| v.as_str()))
        })
        .unwrap_or("1.0.0")
        .to_string();

    let version_code = manifest
        .as_ref()
        .and_then(|m| m.get("versionCode").or_else(|| m.pointer("/version/code")))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .unwrap_or(100) as u32;

    let android_dist = manifest
        .as_ref()
        .and_then(|m| m.pointer("/app-plus/distribute/android"));

    let default_uni_pkg = raw_app_id
        .map(|id| {
            let cleaned: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            if cleaned.is_empty() {
                String::new()
            } else {
                format!("uni.app.{cleaned}")
            }
        })
        .unwrap_or_default();

    let application_id = android_dist
        .and_then(|a| a.get("packagename").and_then(|v| v.as_str()))
        .or_else(|| {
            manifest
                .as_ref()
                .and_then(|m| m.pointer("/app-android/distribute/packagename"))
                .and_then(|v| v.as_str())
        })
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or(default_uni_pkg);

    let abi_filters = android_dist
        .and_then(|a| a.get("abiFilters").and_then(|v| v.as_array()))
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec!["armeabi-v7a".to_string(), "arm64-v8a".to_string()]);

    let min_sdk = android_dist
        .and_then(|a| a.get("minSdkVersion"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .unwrap_or(21) as u32;

    let target_sdk = android_dist
        .and_then(|a| a.get("targetSdkVersion"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .unwrap_or(34) as u32;

    // 5. 自动映射 sdkConfigs -> 三方模块配方
    let mut enabled_recipes: HashMap<String, EnabledRecipeState> = HashMap::new();
    if let Some(sdk_cfg) = manifest
        .as_ref()
        .and_then(|m| m.pointer("/app-plus/distribute/sdkConfigs"))
    {
        if sdk_cfg.pointer("/payment/weixin").is_some() || sdk_cfg.pointer("/oauth/weixin").is_some()
        {
            let wx_appid = sdk_cfg
                .pointer("/payment/weixin/appid")
                .or_else(|| sdk_cfg.pointer("/oauth/weixin/appid"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut params = HashMap::new();
            params.insert("WX_APPID".to_string(), wx_appid);
            enabled_recipes.insert(
                "wx-pay-oauth".to_string(),
                EnabledRecipeState {
                    enabled: true,
                    params,
                },
            );
        }
        if sdk_cfg.pointer("/payment/alipay").is_some() {
            enabled_recipes.insert(
                "alipay".to_string(),
                EnabledRecipeState {
                    enabled: true,
                    params: HashMap::new(),
                },
            );
        }
        if sdk_cfg.pointer("/maps/amap").is_some() || sdk_cfg.pointer("/geolocation/amap").is_some()
        {
            let key = sdk_cfg
                .pointer("/maps/amap/appkey_android")
                .or_else(|| sdk_cfg.pointer("/geolocation/amap/appkey_android"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut params = HashMap::new();
            params.insert("AMAP_API_KEY".to_string(), key);
            enabled_recipes.insert(
                "amap".to_string(),
                EnabledRecipeState {
                    enabled: true,
                    params,
                },
            );
        }
        if sdk_cfg.pointer("/push/unipush").is_some() {
            let mut params = HashMap::new();
            params.insert(
                "GETUI_APPID".to_string(),
                sdk_cfg
                    .pointer("/push/unipush/appid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            );
            params.insert(
                "HUAWEI_APPID".to_string(),
                sdk_cfg
                    .pointer("/push/unipush/hms/appid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            );
            params.insert(
                "XIAOMI_APPID".to_string(),
                sdk_cfg
                    .pointer("/push/unipush/xiaomi/appid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            );
            enabled_recipes.insert(
                "unipush2".to_string(),
                EnabledRecipeState {
                    enabled: true,
                    params,
                },
            );
        }
        if sdk_cfg.pointer("/share/weixin").is_some() || sdk_cfg.pointer("/share/qq").is_some() {
            let mut params = HashMap::new();
            params.insert(
                "QQ_APPID".to_string(),
                sdk_cfg
                    .pointer("/share/qq/appid")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            );
            enabled_recipes.insert(
                "share-wx".to_string(),
                EnabledRecipeState {
                    enabled: true,
                    params,
                },
            );
        }
    }

    // 6. 探测 UTS 插件
    let mut uts_set = HashSet::new();
    for (rel, _) in &valid_rel_paths {
        let trimmed = rel.strip_prefix("src/").unwrap_or(rel);
        if let Some(rest) = trimmed.strip_prefix("uni_modules/") {
            if let Some((mod_name, tail)) = rest.split_once('/') {
                if tail.starts_with("utssdk/") {
                    uts_set.insert(mod_name.to_string());
                }
            }
        }
    }
    let mut uts_detected: Vec<String> = uts_set.into_iter().collect();
    uts_detected.sort();

    // 7. 探测本地自研 .aar 插件
    let mut native_plugins = Vec::new();
    for (rel, abs) in &valid_rel_paths {
        if rel.to_lowercase().ends_with(".aar") {
            let base = abs
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "CustomPlugin".to_string());
            let clean_cls: String = base.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            native_plugins.push(NativePluginItem {
                id: format!("np-{}", uuid::Uuid::new_v4().simple()),
                name: base,
                aar_path: abs.to_string_lossy().to_string(),
                class_name: format!("com.corp.plugin.{}Module", clean_cls),
                plugin_type: "module".to_string(),
                hooks_class: String::new(),
            });
        }
    }

    // 8. 探测图标与启动图
    let icon_path = valid_rel_paths
        .iter()
        .find(|(r, _)| {
            let lower = r.to_lowercase();
            lower.ends_with("/icon.png")
                || lower == "icon.png"
                || lower.ends_with("/logo.png")
                || lower == "logo.png"
        })
        .or_else(|| {
            valid_rel_paths.iter().find(|(r, _)| {
                let lower = r.to_lowercase();
                lower.contains("unpackage/res/icons/") && lower.ends_with(".png")
            })
        })
        .map(|(_, p)| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let splash_hit = valid_rel_paths.iter().find(|(r, _)| {
        let lower = r.to_lowercase();
        lower.ends_with("/splash.9.png")
            || lower == "splash.9.png"
            || lower.ends_with("/splash.png")
            || lower == "splash.png"
    });
    let splash_path = splash_hit
        .map(|(_, p)| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let splash_is_nine_patch = splash_path.to_lowercase().ends_with(".9.png");

    let dir_str = dir.to_string_lossy().to_string();
    let resource_source = match resource_type {
        "CliViteProject" => ResourceSource::CliViteProject {
            project_dir: dir_str.clone(),
            package_manager,
            build_script,
            node_version,
            dist_relative_path: "dist/build/app".to_string(),
        },
        "ExportedDir" => ResourceSource::ExportedDir {
            path: dir_str.clone(),
        },
        _ => ResourceSource::HBuilderXProject {
            project_dir: dir_str.clone(),
            project_name: folder_name.clone(),
        },
    };

    let project_kind = classify_project_kind(
        manifest.as_ref(),
        pkg_json.as_ref(),
        &valid_rel_paths,
        Some(dir),
    );

    Ok(ScannedProjectDraft {
        folder_name,
        scanned_dir: dir_str,
        scanned_files_count: valid_rel_paths.len(),
        manifest_path: manifest_rel,
        resource_type: resource_type.to_string(),
        project_kind,
        app_id,
        app_name,
        application_id,
        version_name,
        version_code,
        abi_filters,
        min_sdk,
        target_sdk,
        resource_source,
        enabled_recipes,
        uts_detected,
        native_plugins,
        icon_path,
        splash_path,
        splash_is_nine_patch,
    })
}

/// 快速判断传统 uni-app 本次构建是否真正需要执行耗时数秒的前端无头/CLI 编译（命中缓存则无需预热 Gradle Daemon）
pub fn will_run_headless_frontend_build(
    project: &ProjectConfig,
    settings: &GlobalSettings,
    workspace_dir: &Path,
    runtime_envs: &HashMap<String, String>,
) -> bool {
    match &project.resource_source {
        ResourceSource::ExportedDir { .. } => false,
        ResourceSource::HBuilderXProject { project_dir, .. } => {
            let pdir = PathBuf::from(project_dir);
            if !pdir.exists() {
                return false;
            }
            let Some(compiler) =
                crate::core::uni_compiler::resolve_headless_compiler(settings, Some(runtime_envs))
            else {
                return false;
            };
            let stage_www = workspace_dir.join(".www-stage");
            let fp_file = workspace_dir.join(".frontend-stage-fp");
            let fp_key = format!("uniapp|compiler={}", compiler.compiler_dir.display());
            let current_fp = compute_source_tree_fingerprint(&pdir, &fp_key);
            let prev_fp = std::fs::read_to_string(&fp_file).unwrap_or_default();
            !(prev_fp.trim() == current_fp && stage_www.join("manifest.json").exists())
        }
        ResourceSource::CliViteProject {
            project_dir,
            build_script,
            ..
        } => {
            let pdir = PathBuf::from(project_dir);
            let has_script = pdir
                .join("package.json")
                .exists()
                .then(|| std::fs::read_to_string(pdir.join("package.json")).ok())
                .flatten()
                .and_then(|s| parse_jsonc_str(&s).ok())
                .and_then(|v| v.pointer(&format!("/scripts/{build_script}")).cloned())
                .is_some();
            if has_script {
                return true;
            }
            let Some(compiler) =
                crate::core::uni_compiler::resolve_headless_compiler(settings, Some(runtime_envs))
            else {
                return false;
            };
            let stage_www = workspace_dir.join(".www-stage");
            let fp_file = workspace_dir.join(".frontend-stage-fp");
            let fp_key = format!("uniapp|compiler={}", compiler.compiler_dir.display());
            let current_fp = compute_source_tree_fingerprint(&pdir, &fp_key);
            let prev_fp = std::fs::read_to_string(&fp_file).unwrap_or_default();
            !(prev_fp.trim() == current_fp && stage_www.join("manifest.json").exists())
        }
    }
}

/// 在打包第 1 阶段准备并装填标准 uni-app www 资源（支持免开 HBuilderX 直接无头编译、差量同步与实时取消）
pub async fn prepare_app_resources<F>(
    project: &ProjectConfig,
    settings: &GlobalSettings,
    runtime_envs: &HashMap<String, String>,
    target_apps_dir: &Path,
    sdk_version: Option<&str>,
    cancel_token: Option<&CancellationToken>,
    child_pid_slot: Option<&Arc<Mutex<Option<u32>>>>,
    mut on_log: F,
) -> AppResult<Vec<String>>
where
    F: FnMut(&str, String) + Send,
{
    ensure_dir(target_apps_dir)?;
    // 仅清理非当前 app_id 的历史残留目录，保留当前 dst_www 以支持差量同步
    if let Ok(entries) = std::fs::read_dir(target_apps_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name != project.app_id {
                let p = entry.path();
                if p.is_dir() {
                    let _ = std::fs::remove_dir_all(&p);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
    let dst_www = target_apps_dir.join(&project.app_id).join("www");
    ensure_dir(&dst_www)?;

    let source_www_dir: PathBuf;

    match &project.resource_source {
        ResourceSource::ExportedDir { path } => {
            let p = PathBuf::from(path);
            source_www_dir = resolve_exported_www_dir(&p, &project.app_id)?;
        }
        ResourceSource::HBuilderXProject { project_dir, .. } => {
            let pdir = PathBuf::from(project_dir);
            if !pdir.exists() {
                return Err(AppError::not_found(format!(
                    "项目源码目录不存在: {project_dir}"
                )));
            }

            // 1. 优先直接无头调用 uni-app 编译器（带源码树指纹缓存，未改代码直接跳过重复编译）
            if let Some(compiler) =
                crate::core::uni_compiler::resolve_headless_compiler(settings, Some(runtime_envs))
            {
                let ws_root = target_apps_dir
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .unwrap_or(target_apps_dir);
                let stage_www = ws_root.join(".www-stage");
                let fp_file = ws_root.join(".frontend-stage-fp");
                let fp_key = format!("uniapp|compiler={}", compiler.compiler_dir.display());
                let current_fp = compute_source_tree_fingerprint(&pdir, &fp_key);
                let prev_fp = std::fs::read_to_string(&fp_file).unwrap_or_default();

                if prev_fp.trim() == current_fp && stage_www.join("manifest.json").exists() {
                    on_log(
                        "info",
                        "  源码树未变化，命中前端无头编译缓存，跳过重复编译（改任意源码文件即自动重新编译）"
                            .to_string(),
                    );
                } else {
                    crate::core::uni_compiler::compile_uniapp_headless(
                        &compiler,
                        &pdir,
                        &stage_www,
                        runtime_envs,
                        cancel_token,
                        child_pid_slot,
                        &mut on_log,
                    )
                    .await?;
                    let _ = std::fs::write(&fp_file, &current_fp);
                }
                source_www_dir = stage_www;
            } else {
                // 2. 若未检测到无头编译器，尝试复用已手动导出的 unpackage/resources 目录
                let fallback = pdir.join("unpackage").join("resources");
                if fallback.exists() {
                    on_log(
                        "warn",
                        format!(
                            "未检测到无头编译器，已自动使用已有导出目录: {}（建议在「环境与 SDK」一键安装独立托管编译器）",
                            fallback.display()
                        ),
                    );
                    source_www_dir = resolve_exported_www_dir(&fallback, &project.app_id)?;
                } else {
                    return Err(AppError::coded(
                        "UNI_COMPILER_NOT_FOUND",
                        "未检测到可用的 uni-app 无头编译器",
                        Some("请前往「环境与 SDK」点击「一键安装独立托管编译器」（免装 HBuilderX）。".to_string()),
                        None,
                    ));
                }
            }
        }
        ResourceSource::CliViteProject {
            project_dir,
            package_manager,
            build_script,
            dist_relative_path,
            ..
        } => {
            let pdir = PathBuf::from(project_dir);
            if !pdir.exists() {
                return Err(AppError::not_found(format!(
                    "CLI/Vite 项目目录不存在: {project_dir}"
                )));
            }

            // 检查 package.json 是否真的定义了该脚本，若无则无缝改用无头编译器
            let has_script = pdir
                .join("package.json")
                .exists()
                .then(|| std::fs::read_to_string(pdir.join("package.json")).ok())
                .flatten()
                .and_then(|s| parse_jsonc_str(&s).ok())
                .and_then(|v| v.pointer(&format!("/scripts/{build_script}")).cloned())
                .is_some();

            if has_script {
                on_log(
                    "info",
                    format!("> {package_manager} run {build_script} (cwd: {project_dir})"),
                );
                let mut cmd = new_hidden_command("cmd.exe");
                cmd.args(["/C", package_manager, "run", build_script])
                    .current_dir(&pdir)
                    .envs(runtime_envs);

                let status = run_streaming_command(
                    cmd,
                    None,
                    cancel_token,
                    child_pid_slot,
                    |is_err, line| {
                        on_log(if is_err { "warn" } else { "info" }, line);
                    },
                )
                .await?;
                if !status.success() {
                    return Err(AppError::coded(
                        "VITE_BUILD_FAILED",
                        format!("{package_manager} run {build_script} 编译失败"),
                        Some("请检查前端构建日志，或在「环境与 SDK」确认 mise 已安装对应的 Node/pnpm 版本。".to_string()),
                        None,
                    ));
                }
                let dist_dir = pdir.join(dist_relative_path);
                if !dist_dir.exists() {
                    return Err(AppError::not_found(format!(
                        "前端编译完成但未找到产物目录: {}",
                        dist_dir.display()
                    )));
                }
                source_www_dir = dist_dir;
            } else if let Some(compiler) =
                crate::core::uni_compiler::resolve_headless_compiler(settings, Some(runtime_envs))
            {
                on_log(
                    "info",
                    format!("  package.json 未定义 {build_script}，自动切换为无头编译器直接构建"),
                );
                let stage_www = target_apps_dir
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                    .map(|ws| ws.join(".www-stage"))
                    .unwrap_or_else(|| target_apps_dir.join(".www-stage"));
                crate::core::uni_compiler::compile_uniapp_headless(
                    &compiler,
                    &pdir,
                    &stage_www,
                    runtime_envs,
                    cancel_token,
                    child_pid_slot,
                    &mut on_log,
                )
                .await?;
                source_www_dir = stage_www;
            } else {
                return Err(AppError::coded(
                    "UNI_COMPILER_NOT_FOUND",
                    format!("package.json 缺少 {build_script} 脚本且未检测到无头编译器"),
                    Some("请前往「环境与 SDK」一键安装独立托管编译器。".to_string()),
                    None,
                ));
            }
        }
    }

    let stats = sync_dir_incremental(&source_www_dir, &dst_www, &[".git", "node_modules"], false)?;
    on_log(
        "info",
        format!(
            "  差量同步 www 资源完成（更新 {} / 命中缓存 {} / 清理 {}）",
            stats.updated, stats.skipped, stats.removed
        ),
    );

    // 校验 manifest.json 一致性、编译器版本对齐检查与可选 ignoreVersion 注入
    let manifest_file = dst_www.join("manifest.json");
    if manifest_file.exists() {
        if let Ok(text) = std::fs::read_to_string(&manifest_file) {
            if let Ok(mut m) = parse_jsonc_str(&text) {
                let id_in_manifest = m
                    .get("id")
                    .or_else(|| m.get("appid"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !id_in_manifest.is_empty() && id_in_manifest != project.app_id {
                    on_log(
                        "warn",
                        format!(
                            "注意：资源 manifest.json 中的 id ({id_in_manifest}) 与项目配置 AppID ({}) 不一致，请核对。",
                            project.app_id
                        ),
                    );
                } else {
                    on_log(
                        "info",
                        format!("  校验 manifest.json 一致通过: id={}", project.app_id),
                    );
                }

                // 复核产物 compilerVersion 与所选离线 SDK 版本是否对齐
                if let (Some(cv), Some(sv)) = (read_www_compiler_version(&m), sdk_version) {
                    if !is_runtime_version_aligned(&cv, sv) {
                        let already_ignored =
                            read_manifest_ignore_version(&m) || project.ignore_runtime_version_mismatch;
                        on_log(
                            "warn",
                            format!(
                                "注意：编译产物版本 ({cv}) 与所选 DCloud 离线 SDK ({sv}) 不一致{}。建议对齐离线 SDK 或前端 CLI 版本。",
                                if already_ignored {
                                    "（已启用 ignoreVersion 忽略启动弹窗）"
                                } else {
                                    "（装机启动时将弹出 HTML5+ Runtime 版本不匹配提示）"
                                }
                            ),
                        );
                    } else {
                        on_log(
                            "info",
                            format!("  编译器版本 ({cv}) 与 DCloud 离线 SDK ({sv}) 对齐通过"),
                        );
                    }
                }

                // 若用户勾选了「自动注入 ignoreVersion: true」，仅在工作区产物 manifest.json 写入，不改源码
                if project.ignore_runtime_version_mismatch && !read_manifest_ignore_version(&m) {
                    if let Some(root_obj) = m.as_object_mut() {
                        let plus_val = root_obj
                            .entry("plus".to_string())
                            .or_insert_with(|| serde_json::json!({}));
                        if let Some(plus_obj) = plus_val.as_object_mut() {
                            let compat_val = plus_obj
                                .entry("compatible".to_string())
                                .or_insert_with(|| serde_json::json!({}));
                            if let Some(compat_obj) = compat_val.as_object_mut() {
                                compat_obj.insert("ignoreVersion".to_string(), Value::Bool(true));
                                if let Ok(patched) = serde_json::to_string_pretty(&m) {
                                    let _ = write_if_changed(&manifest_file, patched);
                                    on_log(
                                        "info",
                                        "  已自动向工作区产物 www/manifest.json 写入 plus.compatible.ignoreVersion = true（消除手机端版本不匹配弹窗）".to_string(),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    on_log(
        "info",
        format!("  已装填最新 App 资源至 {}", dst_www.display()),
    );

    // 探测 uni_modules (UTS)
    let mut detected_uts = project.uts.detected_modules.clone();
    let check_dir = dst_www.join("uni_modules");
    if check_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&check_dir) {
            for entry in entries.flatten() {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !detected_uts.contains(&name) {
                        detected_uts.push(name);
                    }
                }
            }
        }
    }

    Ok(detected_uts)
}

fn resolve_exported_www_dir(root: &Path, app_id: &str) -> AppResult<PathBuf> {
    if !root.exists() {
        return Err(AppError::not_found(format!(
            "导出资源目录不存在: {}",
            root.display()
        )));
    }
    if root.join("manifest.json").exists() {
        return Ok(root.to_path_buf());
    }
    if root.join("www").join("manifest.json").exists() {
        return Ok(root.join("www"));
    }
    let by_id = root.join(app_id).join("www");
    if by_id.exists() {
        return Ok(by_id);
    }
    // 自动搜索子目录中的 __UNI__xxx/www
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("www");
            if candidate.join("manifest.json").exists() {
                return Ok(candidate);
            }
        }
    }
    Err(AppError::not_found(format!(
        "在 {} 中未找到有效的 www/manifest.json 资源目录",
        root.display()
    )))
}

/// 在保留 JSONC 注释与排版的前提下，原地更新 manifest.json 中的版本号字段
pub fn patch_manifest_version_text(
    raw: &str,
    version_name: &str,
    version_code: u32,
) -> Option<String> {
    let safe_name = version_name.trim().replace('"', "");
    if safe_name.is_empty() {
        return None;
    }
    let code_str = version_code.to_string();
    let mut updated = raw.to_string();
    let mut matched_any = false;

    static RE_VNAME: OnceLock<Regex> = OnceLock::new();
    static RE_VCODE_STR: OnceLock<Regex> = OnceLock::new();
    static RE_VCODE_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_VER_BLOCK: OnceLock<Regex> = OnceLock::new();
    static RE_NAME: OnceLock<Regex> = OnceLock::new();
    static RE_CODE_STR: OnceLock<Regex> = OnceLock::new();
    static RE_CODE_NUM: OnceLock<Regex> = OnceLock::new();

    // 1. uni-app 源码 manifest.json: "versionName": "1.0.0" / "versionCode": "100" 或 100
    let re_vname = RE_VNAME.get_or_init(|| Regex::new(r#"("versionName"\s*:\s*)"[^"]*""#).unwrap());
    if re_vname.is_match(&updated) {
        updated = re_vname
            .replace(&updated, format!(r#"${{1}}"{safe_name}""#))
            .to_string();
        matched_any = true;
    }
    let re_vcode_str =
        RE_VCODE_STR.get_or_init(|| Regex::new(r#"("versionCode"\s*:\s*)"[^"]*""#).unwrap());
    if re_vcode_str.is_match(&updated) {
        updated = re_vcode_str
            .replace(&updated, format!(r#"${{1}}"{code_str}""#))
            .to_string();
        matched_any = true;
    } else {
        let re_vcode_num =
            RE_VCODE_NUM.get_or_init(|| Regex::new(r#"("versionCode"\s*:\s*)\d+"#).unwrap());
        if re_vcode_num.is_match(&updated) {
            updated = re_vcode_num
                .replace(&updated, format!(r#"${{1}}{code_str}"#))
                .to_string();
            matched_any = true;
        }
    }

    // 2. 导出产物 www/manifest.json: "version": { "name": "1.0.0", "code": "100" }
    if !matched_any {
        let re_ver_block =
            RE_VER_BLOCK.get_or_init(|| Regex::new(r#"(?s)("version"\s*:\s*\{[^}]*\})"#).unwrap());
        if let Some(m) = re_ver_block.find(&updated) {
            let mut block = m.as_str().to_string();
            let re_name = RE_NAME.get_or_init(|| Regex::new(r#"("name"\s*:\s*)"[^"]*""#).unwrap());
            block = re_name
                .replace(&block, format!(r#"${{1}}"{safe_name}""#))
                .to_string();
            let re_code_str =
                RE_CODE_STR.get_or_init(|| Regex::new(r#"("code"\s*:\s*)"[^"]*""#).unwrap());
            if re_code_str.is_match(&block) {
                block = re_code_str
                    .replace(&block, format!(r#"${{1}}"{code_str}""#))
                    .to_string();
            } else {
                let re_code_num =
                    RE_CODE_NUM.get_or_init(|| Regex::new(r#"("code"\s*:\s*)\d+"#).unwrap());
                if re_code_num.is_match(&block) {
                    block = re_code_num
                        .replace(&block, format!(r#"${{1}}{code_str}"#))
                        .to_string();
                }
            }
            updated.replace_range(m.range(), &block);
        }
    }

    if updated != raw {
        Some(updated)
    } else {
        None
    }
}

/// 判定项目工程类型："uniapp" | "uniappx_vapor" | "uniappx_vdom"
pub fn classify_project_kind(
    manifest: Option<&Value>,
    pkg_json: Option<&Value>,
    rel_paths: &[(String, PathBuf)],
    project_dir: Option<&Path>,
) -> String {
    let ux_node = manifest.and_then(|m| m.get("uni-app-x"));
    let has_uvue_file = rel_paths
        .iter()
        .any(|(r, _)| r.to_lowercase().ends_with(".uvue"))
        || project_dir
            .map(|d| d.join("App.uvue").exists() || d.join("src").join("App.uvue").exists())
            .unwrap_or(false);

    if ux_node.is_none() && !has_uvue_file {
        return "uniapp".to_string();
    }

    // 1. 最权威依据：manifest.json 的 uni-app-x.vapor 及 Vapor 专属字段
    if let Some(ux) = ux_node {
        if let Some(v) = ux.get("vapor") {
            if let Some(b) = v.as_bool() {
                return if b {
                    "uniappx_vapor".to_string()
                } else {
                    "uniappx_vdom".to_string()
                };
            }
            if let Some(s) = v.as_str() {
                let s_low = s.trim().to_ascii_lowercase();
                if s_low == "true" || s_low == "1" {
                    return "uniappx_vapor".to_string();
                }
                if s_low == "false" || s_low == "0" {
                    return "uniappx_vdom".to_string();
                }
            }
        }
        if ux.get("vapor-render-target").is_some()
            || ux.get("vapor-default-script-lang").is_some()
        {
            return "uniappx_vapor".to_string();
        }
    }

    // 2. 辅助线索：package.json 构建脚本中的 UNI_APP_X_VAPOR 环境变量
    if let Some(scripts) = pkg_json
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_object())
    {
        let has_vapor_script = scripts.values().filter_map(|v| v.as_str()).any(|cmd| {
            let up = cmd.to_ascii_uppercase();
            up.contains("UNI_APP_X_VAPOR=TRUE") || up.contains("UNI_APP_X_VAPOR=1")
        });
        if has_vapor_script {
            return "uniappx_vapor".to_string();
        }
    }

    // 3. 辅助线索：unpackage/cache/vapor 缓存目录
    let has_vapor_cache = rel_paths.iter().any(|(r, _)| {
        let lower = r.to_ascii_lowercase();
        lower.contains("unpackage/cache/vapor/")
    }) || project_dir
        .map(|d| d.join("unpackage").join("cache").join("vapor").exists())
        .unwrap_or(false);
    if has_vapor_cache {
        return "uniappx_vapor".to_string();
    }

    // 4. 官方默认 vapor=false，即 VDOM 模式
    "uniappx_vdom".to_string()
}

/// 根据已导入项目的物理目录/manifest.json 动态探测最新工程类型（支持历史 "uniappx" 升级与 manifest 切换）
pub fn detect_project_kind_for_project(project: &ProjectConfig) -> Option<String> {
    let project_dir = match &project.resource_source {
        ResourceSource::ExportedDir { path } => PathBuf::from(path),
        ResourceSource::HBuilderXProject { project_dir, .. }
        | ResourceSource::CliViteProject { project_dir, .. } => PathBuf::from(project_dir),
    };
    let manifest_path = resolve_project_manifest_path(project);
    let manifest = manifest_path.as_deref().and_then(read_jsonc_file);
    let pkg_json = read_jsonc_file(&project_dir.join("package.json"));

    if manifest.is_none()
        && !project_dir.join("App.uvue").exists()
        && !project_dir.join("src").join("App.uvue").exists()
    {
        return None;
    }

    Some(classify_project_kind(
        manifest.as_ref(),
        pkg_json.as_ref(),
        &[],
        Some(&project_dir),
    ))
}

/// 定位当前项目对应的 manifest.json 物理路径
pub fn resolve_project_manifest_path(project: &ProjectConfig) -> Option<PathBuf> {
    match &project.resource_source {
        ResourceSource::CliViteProject { project_dir, .. }
        | ResourceSource::HBuilderXProject { project_dir, .. } => {
            let pdir = PathBuf::from(project_dir);
            ["src/manifest.json", "manifest.json"]
                .iter()
                .map(|rel| pdir.join(rel))
                .find(|p| p.exists())
        }
        ResourceSource::ExportedDir { path } => {
            resolve_exported_www_dir(Path::new(path), &project.app_id)
                .ok()
                .map(|www| www.join("manifest.json"))
                .filter(|p| p.exists())
        }
    }
}

/// 将 App 中修改后的 versionName / versionCode 同步写回项目源码的 manifest.json
pub fn sync_version_to_manifest(project: &ProjectConfig) -> AppResult<Option<PathBuf>> {
    let Some(path) = resolve_project_manifest_path(project) else {
        return Ok(None);
    };
    let raw = std::fs::read_to_string(&path)?;
    if let Some(updated) =
        patch_manifest_version_text(&raw, &project.version_name, project.version_code)
    {
        std::fs::write(&path, updated)?;
        return Ok(Some(path));
    }
    Ok(None)
}

fn extract_permission_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    static RE_PERM_NAME: OnceLock<Regex> = OnceLock::new();
    let re = RE_PERM_NAME.get_or_init(|| Regex::new(r#"android:name\s*=\s*["']([^"']+)["']"#).unwrap());
    if let Some(cap) = re.captures(trimmed) {
        return Some(cap[1].trim().to_string());
    }
    Some(trimmed.to_string())
}

fn read_manifest_android_from_value(
    parsed: Option<&Value>,
    path: Option<PathBuf>,
    project: &ProjectConfig,
) -> ManifestAndroidConfig {
    let app_name = parsed
        .and_then(|m| m.get("name").and_then(|v| v.as_str()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.app_name)
        .to_string();

    let app_id = parsed
        .and_then(|m| {
            m.get("appid")
                .or_else(|| m.get("id"))
                .and_then(|v| v.as_str())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.app_id)
        .to_string();

    let version_name = parsed
        .and_then(|m| {
            m.get("versionName")
                .or_else(|| m.pointer("/version/name"))
                .and_then(|v| v.as_str())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&project.version_name)
        .to_string();

    let version_code = parsed
        .and_then(|m| m.get("versionCode").or_else(|| m.pointer("/version/code")))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .map(|n| n as u32)
        .unwrap_or(project.version_code);

    let description = parsed
        .and_then(|m| m.get("description").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();

    let android_dist = parsed.and_then(|m| m.pointer("/app-plus/distribute/android"));

    let min_sdk = android_dist
        .and_then(|a| a.get("minSdkVersion"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .map(|n| n as u32)
        .unwrap_or(project.min_sdk);

    let target_sdk = android_dist
        .and_then(|a| a.get("targetSdkVersion"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .map(|n| n as u32)
        .unwrap_or(project.target_sdk);

    let abi_filters = android_dist
        .and_then(|a| a.get("abiFilters").and_then(|v| v.as_array()))
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| project.abi_filters.clone());

    let schemes = android_dist
        .and_then(|a| a.get("schemes"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Array(arr) => arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(","),
            _ => String::new(),
        })
        .unwrap_or_default();

    let screen_orientation = parsed
        .and_then(|m| m.pointer("/app-plus/distribute/orientation"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            let items: Vec<&str> = arr.iter().filter_map(|x| x.as_str()).collect();
            let has_portrait = items.iter().any(|s| s.contains("portrait"));
            let has_landscape = items.iter().any(|s| s.contains("landscape"));
            if has_portrait && has_landscape {
                "auto".to_string()
            } else if has_landscape {
                "landscape-primary".to_string()
            } else {
                "portrait-primary".to_string()
            }
        })
        .unwrap_or_else(|| "portrait-primary".to_string());

    let ignore_version = parsed
        .map(read_manifest_ignore_version)
        .unwrap_or(project.ignore_runtime_version_mismatch);

    let splash_autoclose = parsed
        .and_then(|m| m.pointer("/app-plus/splashscreen/autoclose"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let splash_waiting = parsed
        .and_then(|m| m.pointer("/app-plus/splashscreen/waiting"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let privacy_prompt = parsed
        .and_then(|m| m.pointer("/app-plus/privacy/prompt"))
        .and_then(|v| v.as_str())
        .filter(|s| matches!(*s, "template" | "custom" | "none"))
        .unwrap_or("template")
        .to_string();

    let mut permissions: Vec<String> = Vec::new();
    if let Some(arr) = android_dist.and_then(|a| a.get("permissions").and_then(|v| v.as_array())) {
        for item in arr {
            if let Some(s) = item.as_str().and_then(extract_permission_name) {
                if !permissions.contains(&s) {
                    permissions.push(s);
                }
            }
        }
    }

    let modules = parsed
        .and_then(|m| m.pointer("/app-plus/modules").and_then(|v| v.as_object()))
        .map(|obj| obj.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    ManifestAndroidConfig {
        manifest_path: path.map(|p| p.to_string_lossy().to_string()),
        app_name,
        app_id,
        version_name,
        version_code,
        description,
        min_sdk,
        target_sdk,
        abi_filters,
        schemes,
        screen_orientation,
        ignore_version,
        splash_autoclose,
        splash_waiting,
        privacy_prompt,
        permissions,
        modules,
    }
}

/// 读取项目 manifest.json 中的 Android App 相关配置
pub fn read_manifest_android(project: &ProjectConfig) -> AppResult<ManifestAndroidConfig> {
    let path = resolve_project_manifest_path(project);
    let parsed = path.as_ref().and_then(|p| read_jsonc_file(p));
    Ok(read_manifest_android_from_value(
        parsed.as_ref(),
        path,
        project,
    ))
}

// ==================== 保留源文件格式的 JSONC 局部原位修补器 ====================

fn detect_eol(raw: &str) -> &'static str {
    if raw.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn detect_indent_unit(raw: &str) -> String {
    for line in raw.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
            || trimmed == "}"
            || trimmed == "]"
        {
            continue;
        }
        if line.starts_with('\t') {
            return "\t".to_string();
        }
        let spaces = line.bytes().take_while(|&b| b == b' ').count();
        if spaces > 0 && spaces <= 8 {
            return " ".repeat(spaces);
        }
    }
    "    ".to_string()
}

fn line_indent_at(raw: &str, byte_pos: usize) -> String {
    let before = &raw[..byte_pos];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    raw[line_start..byte_pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn skip_jsonc_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    while i < len {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                if i + 1 < len {
                    i += 2;
                } else {
                    i = len;
                }
            }
            _ => break,
        }
    }
    i
}

fn parse_jsonc_string_span(raw: &str, start: usize) -> Option<(usize, usize, String)> {
    let bytes = raw.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let len = bytes.len();
    while i < len {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => {
                let end = i + 1;
                let unescaped = serde_json::from_str::<String>(&raw[start..end])
                    .unwrap_or_else(|_| raw[start + 1..i].to_string());
                return Some((start, end, unescaped));
            }
            _ => i += 1,
        }
    }
    None
}

fn parse_jsonc_value_span(raw: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = raw.as_bytes();
    let i = skip_jsonc_ws_and_comments(bytes, start);
    if i >= bytes.len() {
        return None;
    }
    match bytes[i] {
        b'"' => parse_jsonc_string_span(raw, i).map(|(s, e, _)| (s, e)),
        b'{' | b'[' => {
            let open = bytes[i];
            let close = if open == b'{' { b'}' } else { b']' };
            let mut depth = 0usize;
            let mut pos = i;
            let len = bytes.len();
            while pos < len {
                match bytes[pos] {
                    b'"' => {
                        let (_, end, _) = parse_jsonc_string_span(raw, pos)?;
                        pos = end;
                    }
                    b'/' if pos + 1 < len && bytes[pos + 1] == b'/' => {
                        pos += 2;
                        while pos < len && bytes[pos] != b'\n' {
                            pos += 1;
                        }
                    }
                    b'/' if pos + 1 < len && bytes[pos + 1] == b'*' => {
                        pos += 2;
                        while pos + 1 < len && !(bytes[pos] == b'*' && bytes[pos + 1] == b'/') {
                            pos += 1;
                        }
                        pos = if pos + 1 < len { pos + 2 } else { len };
                    }
                    b if b == open => {
                        depth += 1;
                        pos += 1;
                    }
                    b if b == close => {
                        depth -= 1;
                        pos += 1;
                        if depth == 0 {
                            return Some((i, pos));
                        }
                    }
                    _ => pos += 1,
                }
            }
            None
        }
        _ => {
            let mut pos = i;
            let len = bytes.len();
            while pos < len {
                match bytes[pos] {
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' => break,
                    b'/' if pos + 1 < len && (bytes[pos + 1] == b'/' || bytes[pos + 1] == b'*') => {
                        break
                    }
                    _ => pos += 1,
                }
            }
            if pos > i {
                Some((i, pos))
            } else {
                None
            }
        }
    }
}

#[derive(Debug, Clone)]
struct JsoncEntry {
    key: String,
    key_start: usize,
    val_start: usize,
    val_end: usize,
    comma_pos: Option<usize>,
}

fn scan_object_entries(raw: &str, obj_start: usize, obj_end: usize) -> Vec<JsoncEntry> {
    let bytes = raw.as_bytes();
    let mut entries = Vec::new();
    if obj_start >= obj_end || bytes.get(obj_start) != Some(&b'{') {
        return entries;
    }
    let mut pos = obj_start + 1;
    let limit = obj_end.saturating_sub(1);
    while pos < limit {
        pos = skip_jsonc_ws_and_comments(bytes, pos);
        if pos >= limit || bytes[pos] == b'}' {
            break;
        }
        let Some((key_start, key_end, key)) = parse_jsonc_string_span(raw, pos) else {
            break;
        };
        pos = skip_jsonc_ws_and_comments(bytes, key_end);
        if pos >= limit || bytes[pos] != b':' {
            break;
        }
        pos += 1;
        let Some((val_start, val_end)) = parse_jsonc_value_span(raw, pos) else {
            break;
        };
        pos = skip_jsonc_ws_and_comments(bytes, val_end);
        let comma_pos = if pos < limit && bytes[pos] == b',' {
            let c = pos;
            pos += 1;
            Some(c)
        } else {
            None
        };
        entries.push(JsoncEntry {
            key,
            key_start,
            val_start,
            val_end,
            comma_pos,
        });
    }
    entries
}

fn find_root_object_span(raw: &str) -> Option<(usize, usize)> {
    let start = raw.strip_prefix('\u{feff}').map(|_| 3).unwrap_or(0);
    let (s, e) = parse_jsonc_value_span(raw, start)?;
    if raw.as_bytes().get(s) == Some(&b'{') {
        Some((s, e))
    } else {
        None
    }
}

fn format_string_array_aligned(
    items: &[String],
    base_indent: &str,
    indent_unit: &str,
    eol: &str,
) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    let item_indent = format!("{base_indent}{indent_unit}");
    let mut out = String::from("[");
    out.push_str(eol);
    for (idx, item) in items.iter().enumerate() {
        out.push_str(&item_indent);
        out.push_str(&serde_json::to_string(item).unwrap_or_else(|_| format!(r#""{item}""#)));
        if idx + 1 < items.len() {
            out.push(',');
        }
        out.push_str(eol);
    }
    out.push_str(base_indent);
    out.push(']');
    out
}

/// 在不破坏注释、键顺序、缩进与换行符的前提下，按路径原位写入 JSONC 值
fn jsonc_set_value(
    raw: &mut String,
    path: &[&str],
    value_builder: impl Fn(&str, &str, &str) -> String,
    eol: &str,
    indent_unit: &str,
) -> bool {
    if path.is_empty() {
        return false;
    }
    let Some((mut cur_start, mut cur_end)) = find_root_object_span(raw) else {
        return false;
    };

    // 1. 逐层向下定位父对象；缺失时原位插入空对象 {}
    for depth in 0..path.len() - 1 {
        let seg = path[depth];
        let entries = scan_object_entries(raw, cur_start, cur_end);
        if let Some(entry) = entries.into_iter().find(|e| e.key == seg) {
            if raw.as_bytes().get(entry.val_start) == Some(&b'{') {
                cur_start = entry.val_start;
                cur_end = entry.val_end;
                continue;
            } else {
                raw.replace_range(entry.val_start..entry.val_end, "{}");
                cur_start = entry.val_start;
                cur_end = entry.val_start + 2;
                continue;
            }
        }
        // 父对象不存在，插入 `"seg": {}` 后重新定位
        if !jsonc_insert_into_object(raw, cur_start, cur_end, seg, |_, _, _| "{}".to_string(), eol, indent_unit) {
            return false;
        }
        // 重新从根定位到刚插入的对象
        let Some((mut rs, mut re)) = find_root_object_span(raw) else {
            return false;
        };
        for &p in &path[..=depth] {
            let es = scan_object_entries(raw, rs, re);
            let Some(found) = es.into_iter().find(|e| e.key == p) else {
                return false;
            };
            rs = found.val_start;
            re = found.val_end;
        }
        cur_start = rs;
        cur_end = re;
    }

    // 2. 在目标父对象中更新或插入叶子字段
    let leaf = path[path.len() - 1];
    let entries = scan_object_entries(raw, cur_start, cur_end);
    if let Some(entry) = entries.into_iter().find(|e| e.key == leaf) {
        let base_indent = line_indent_at(raw, entry.key_start);
        let formatted = value_builder(&base_indent, indent_unit, eol);
        if &raw[entry.val_start..entry.val_end] == formatted {
            return false;
        }
        raw.replace_range(entry.val_start..entry.val_end, &formatted);
        true
    } else {
        jsonc_insert_into_object(raw, cur_start, cur_end, leaf, value_builder, eol, indent_unit)
    }
}

fn jsonc_insert_into_object(
    raw: &mut String,
    obj_start: usize,
    obj_end: usize,
    key: &str,
    value_builder: impl Fn(&str, &str, &str) -> String,
    eol: &str,
    indent_unit: &str,
) -> bool {
    let entries = scan_object_entries(raw, obj_start, obj_end);
    let key_json = serde_json::to_string(key).unwrap_or_else(|_| format!(r#""{key}""#));
    let close_brace_pos = obj_end.saturating_sub(1);

    if let Some(last) = entries.last() {
        let child_indent = line_indent_at(raw, last.key_start);
        let formatted = value_builder(&child_indent, indent_unit, eol);
        let insert_line = format!("{eol}{child_indent}{key_json}: {formatted}");
        if let Some(comma_pos) = last.comma_pos {
            raw.insert_str(comma_pos + 1, &insert_line);
        } else {
            let needs_comma = format!(",{insert_line}");
            raw.insert_str(last.val_end, &needs_comma);
        }
    } else {
        let parent_indent = line_indent_at(raw, obj_start);
        let child_indent = format!("{parent_indent}{indent_unit}");
        let formatted = value_builder(&child_indent, indent_unit, eol);
        let inner = format!("{eol}{child_indent}{key_json}: {formatted}{eol}{parent_indent}");
        raw.replace_range(obj_start + 1..close_brace_pos, &inner);
    }
    true
}

fn jsonc_remove_key(raw: &mut String, path: &[&str]) -> bool {
    if path.is_empty() {
        return false;
    }
    let Some((mut cur_start, mut cur_end)) = find_root_object_span(raw) else {
        return false;
    };
    for &seg in &path[..path.len() - 1] {
        let entries = scan_object_entries(raw, cur_start, cur_end);
        let Some(entry) = entries.into_iter().find(|e| e.key == seg) else {
            return false;
        };
        cur_start = entry.val_start;
        cur_end = entry.val_end;
    }
    let leaf = path[path.len() - 1];
    let entries = scan_object_entries(raw, cur_start, cur_end);
    let Some(idx) = entries.iter().position(|e| e.key == leaf) else {
        return false;
    };
    let target = &entries[idx];

    // 计算要删掉的整行区间
    let line_start = raw[..target.key_start]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let after_end = target.comma_pos.map(|c| c + 1).unwrap_or(target.val_end);
    let mut del_end = after_end;
    let bytes = raw.as_bytes();
    while del_end < bytes.len() && (bytes[del_end] == b' ' || bytes[del_end] == b'\t') {
        del_end += 1;
    }
    if del_end < bytes.len() && bytes[del_end] == b'\r' {
        del_end += 1;
    }
    if del_end < bytes.len() && bytes[del_end] == b'\n' {
        del_end += 1;
    }

    // 如果删除的是最后一个元素且前一个元素带逗号，需同时去掉前一个元素的尾随逗号以保持标准 JSON
    let prev_comma_to_remove = if idx + 1 == entries.len() && idx > 0 {
        entries[idx - 1].comma_pos
    } else {
        None
    };

    raw.replace_range(line_start..del_end, "");
    if let Some(prev_comma) = prev_comma_to_remove {
        if prev_comma < raw.len() && raw.as_bytes()[prev_comma] == b',' {
            raw.remove(prev_comma);
        }
    }
    true
}

/// 仅对实际变更的字段执行原位修补，最大程度保留源文件格式与注释
pub fn patch_manifest_android_text(
    raw: &str,
    cur: &ManifestAndroidConfig,
    cfg: &ManifestAndroidConfig,
) -> Option<String> {
    let eol = detect_eol(raw);
    let indent_unit = detect_indent_unit(raw);
    let mut out = raw.to_string();
    let mut changed = false;

    if cfg.app_name != cur.app_name {
        let v = serde_json::to_string(&cfg.app_name).unwrap();
        changed |= jsonc_set_value(&mut out, &["name"], |_, _, _| v.clone(), eol, &indent_unit);
    }
    if cfg.app_id != cur.app_id {
        let v = serde_json::to_string(&cfg.app_id).unwrap();
        changed |= jsonc_set_value(&mut out, &["appid"], |_, _, _| v.clone(), eol, &indent_unit);
    }
    if cfg.description != cur.description {
        let v = serde_json::to_string(&cfg.description).unwrap();
        changed |= jsonc_set_value(&mut out, &["description"], |_, _, _| v.clone(), eol, &indent_unit);
    }
    if cfg.version_name != cur.version_name {
        let v = serde_json::to_string(&cfg.version_name).unwrap();
        changed |= jsonc_set_value(&mut out, &["versionName"], |_, _, _| v.clone(), eol, &indent_unit);
    }
    if cfg.version_code != cur.version_code {
        // 保留源文件 versionCode 是字符串还是数字的风格
        let keep_number = find_root_object_span(&out)
            .and_then(|(s, e)| {
                scan_object_entries(&out, s, e)
                    .into_iter()
                    .find(|en| en.key == "versionCode")
            })
            .map(|en| out.as_bytes().get(en.val_start) != Some(&b'"'))
            .unwrap_or(false);
        let v = if keep_number {
            cfg.version_code.to_string()
        } else {
            format!(r#""{}""#, cfg.version_code)
        };
        changed |= jsonc_set_value(&mut out, &["versionCode"], |_, _, _| v.clone(), eol, &indent_unit);
    }
    if cfg.ignore_version != cur.ignore_version {
        let v = if cfg.ignore_version { "true" } else { "false" }.to_string();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "compatible", "ignoreVersion"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.splash_autoclose != cur.splash_autoclose {
        let v = if cfg.splash_autoclose { "true" } else { "false" }.to_string();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "splashscreen", "autoclose"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.splash_waiting != cur.splash_waiting {
        let v = if cfg.splash_waiting { "true" } else { "false" }.to_string();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "splashscreen", "waiting"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.privacy_prompt != cur.privacy_prompt {
        let v = serde_json::to_string(&cfg.privacy_prompt).unwrap();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "privacy", "prompt"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.min_sdk != cur.min_sdk {
        let v = cfg.min_sdk.to_string();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "distribute", "android", "minSdkVersion"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.target_sdk != cur.target_sdk {
        let v = cfg.target_sdk.to_string();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "distribute", "android", "targetSdkVersion"],
            |_, _, _| v.clone(),
            eol,
            &indent_unit,
        );
    }
    if cfg.abi_filters != cur.abi_filters {
        let items = cfg.abi_filters.clone();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "distribute", "android", "abiFilters"],
            |base, unit, nl| format_string_array_aligned(&items, base, unit, nl),
            eol,
            &indent_unit,
        );
    }
    if cfg.schemes.trim() != cur.schemes.trim() {
        if cfg.schemes.trim().is_empty() {
            changed |= jsonc_remove_key(&mut out, &["app-plus", "distribute", "android", "schemes"]);
        } else {
            let v = serde_json::to_string(cfg.schemes.trim()).unwrap();
            changed |= jsonc_set_value(
                &mut out,
                &["app-plus", "distribute", "android", "schemes"],
                |_, _, _| v.clone(),
                eol,
                &indent_unit,
            );
        }
    }
    if cfg.screen_orientation != cur.screen_orientation {
        let items: Vec<String> = if cfg.screen_orientation == "auto" {
            vec![
                "portrait-primary".to_string(),
                "landscape-primary".to_string(),
                "portrait-secondary".to_string(),
                "landscape-secondary".to_string(),
            ]
        } else {
            vec![cfg.screen_orientation.clone()]
        };
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "distribute", "orientation"],
            |base, unit, nl| format_string_array_aligned(&items, base, unit, nl),
            eol,
            &indent_unit,
        );
    }
    if cfg.permissions != cur.permissions {
        let items: Vec<String> = cfg
            .permissions
            .iter()
            .map(|p| format!(r#"<uses-permission android:name="{p}"/>"#))
            .collect();
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "distribute", "android", "permissions"],
            |base, unit, nl| format_string_array_aligned(&items, base, unit, nl),
            eol,
            &indent_unit,
        );
    }

    // app-plus.modules 增量增删，保留原已勾选模块里的自定义配置与顺序
    let cur_mods: HashSet<&String> = cur.modules.iter().collect();
    let next_mods: HashSet<&String> = cfg.modules.iter().collect();
    for removed in cur.modules.iter().filter(|m| !next_mods.contains(m)) {
        changed |= jsonc_remove_key(&mut out, &["app-plus", "modules", removed.as_str()]);
    }
    for added in cfg.modules.iter().filter(|m| !cur_mods.contains(m)) {
        changed |= jsonc_set_value(
            &mut out,
            &["app-plus", "modules", added.as_str()],
            |_, _, _| "{}".to_string(),
            eol,
            &indent_unit,
        );
    }

    if changed && out != raw {
        Some(out)
    } else {
        None
    }
}

/// 将可视化编辑后的 Android 配置按源文件格式原位写回 manifest.json（最小化 git diff）
pub fn write_manifest_android(
    project: &ProjectConfig,
    cfg: &ManifestAndroidConfig,
) -> AppResult<Option<PathBuf>> {
    let Some(path) = resolve_project_manifest_path(project) else {
        return Ok(None);
    };

    let raw = std::fs::read_to_string(&path)?;
    let parsed = parse_jsonc_str(&raw).map_err(|e| {
        AppError::invalid_input(
            format!("无法解析 manifest.json: {e}"),
            Some("请检查项目 manifest.json 是否存在语法错误。".to_string()),
        )
    })?;
    let cur = read_manifest_android_from_value(Some(&parsed), Some(path.clone()), project);

    if let Some(updated) = patch_manifest_android_text(&raw, &cur, cfg) {
        // 写回前做一次 JSONC 解析校验，确保绝不写出损坏的 JSON
        parse_jsonc_str(&updated).map_err(|e| {
            AppError::coded(
                "MANIFEST_PATCH_FAILED",
                format!("原位修补 manifest.json 校验失败，已放弃写入: {e}"),
                None,
                None,
            )
        })?;
        std::fs::write(&path, updated)?;
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_patch_manifest_version_preserves_comments() {
        let raw = r#"{
  // 应用名
  "name": "智慧仓储",
  "appid": "__UNI__A82F910",
  "versionName": "2.4.0",
  "versionCode": "240",
  /* 注释保留 */
  "app-plus": {}
}"#;
        let out = patch_manifest_version_text(raw, "2.5.0", 250).unwrap();
        assert!(out.contains("// 应用名"));
        assert!(out.contains("/* 注释保留 */"));
        assert!(out.contains(r#""versionName": "2.5.0""#));
        assert!(out.contains(r#""versionCode": "250""#));
    }

    #[test]
    fn test_extract_permission_name() {
        assert_eq!(
            extract_permission_name(r#"<uses-permission android:name="android.permission.CAMERA"/>"#),
            Some("android.permission.CAMERA".to_string())
        );
        assert_eq!(
            extract_permission_name("android.permission.NFC"),
            Some("android.permission.NFC".to_string())
        );
    }

    #[test]
    fn test_patch_manifest_android_preserves_format_comments_order_and_crlf() {
        let raw = "{\r\n    // 顶部注释\r\n    \"name\" : \"原应用\",\r\n    \"appid\" : \"__UNI__TEST01\",\r\n    \"versionName\" : \"1.0.0\",\r\n    \"versionCode\" : \"100\",\r\n    \"mp-weixin\" : {\r\n        \"appid\" : \"wx123\"\r\n    },\r\n    /* App 配置 */\r\n    \"app-plus\" : {\r\n        \"compatible\" : {\r\n            \"ignoreVersion\" : false\r\n        },\r\n        \"modules\" : {\r\n            \"Camera\" : {}\r\n        }\r\n    }\r\n}\r\n";
        let cur = ManifestAndroidConfig {
            manifest_path: None,
            app_name: "原应用".to_string(),
            app_id: "__UNI__TEST01".to_string(),
            version_name: "1.0.0".to_string(),
            version_code: 100,
            description: String::new(),
            min_sdk: 21,
            target_sdk: 34,
            abi_filters: vec!["armeabi-v7a".to_string(), "arm64-v8a".to_string()],
            schemes: String::new(),
            screen_orientation: "portrait-primary".to_string(),
            ignore_version: false,
            splash_autoclose: true,
            splash_waiting: true,
            privacy_prompt: "template".to_string(),
            permissions: vec![],
            modules: vec!["Camera".to_string()],
        };
        let mut next = cur.clone();
        next.version_name = "1.0.5".to_string();
        next.version_code = 105;
        next.ignore_version = true;
        next.modules = vec!["Camera".to_string(), "Barcode".to_string()];

        let updated = patch_manifest_android_text(raw, &cur, &next).expect("should patch");
        // 必须是合法 JSONC
        let parsed = parse_jsonc_str(&updated).expect("valid jsonc");
        assert_eq!(parsed["versionName"], "1.0.5");
        assert_eq!(parsed["versionCode"], "105");
        assert_eq!(parsed["app-plus"]["compatible"]["ignoreVersion"], true);
        assert!(parsed["app-plus"]["modules"]["Barcode"].is_object());
        // 原注释、键顺序、非 Android 节点、4空格缩进和 CRLF 必须全部原样保留
        assert!(updated.contains("// 顶部注释\r\n"));
        assert!(updated.contains("/* App 配置 */\r\n"));
        assert!(updated.contains("\"mp-weixin\" : {\r\n        \"appid\" : \"wx123\"\r\n    },"));
        assert!(updated.find("\"name\"").unwrap() < updated.find("\"appid\"").unwrap());
        assert!(updated.find("\"mp-weixin\"").unwrap() < updated.find("\"app-plus\"").unwrap());
        assert!(updated.contains("            \"Barcode\": {}"));
    }

    #[test]
    fn test_classify_project_kind_uniapp_vdom_and_vapor() {
        let normal = parse_jsonc_str(r#"{"name":"app","appid":"__UNI__1"}"#).unwrap();
        assert_eq!(classify_project_kind(Some(&normal), None, &[], None), "uniapp");

        let ux_default = parse_jsonc_str(r#"{"name":"ux","uni-app-x":{}}"#).unwrap();
        assert_eq!(
            classify_project_kind(Some(&ux_default), None, &[], None),
            "uniappx_vdom"
        );

        let ux_vdom =
            parse_jsonc_str(r#"{"name":"ux","uni-app-x":{"vapor":false}}"#).unwrap();
        assert_eq!(
            classify_project_kind(Some(&ux_vdom), None, &[], None),
            "uniappx_vdom"
        );

        let ux_vapor =
            parse_jsonc_str(r#"{"name":"ux","uni-app-x":{"vapor":true}}"#).unwrap();
        assert_eq!(
            classify_project_kind(Some(&ux_vapor), None, &[], None),
            "uniappx_vapor"
        );

        let ux_vapor_target = parse_jsonc_str(
            r#"{"name":"ux","uni-app-x":{"vapor-render-target":"bytecode"}}"#,
        )
        .unwrap();
        assert_eq!(
            classify_project_kind(Some(&ux_vapor_target), None, &[], None),
            "uniappx_vapor"
        );

        let uvue_files = vec![("pages/index/index.uvue".to_string(), PathBuf::from("index.uvue"))];
        assert_eq!(
            classify_project_kind(None, None, &uvue_files, None),
            "uniappx_vdom"
        );

        let vapor_pkg = parse_jsonc_str(
            r#"{"scripts":{"build:app":"cross-env UNI_APP_X_VAPOR=true uni build -p app"}}"#,
        )
        .unwrap();
        assert_eq!(
            classify_project_kind(None, Some(&vapor_pkg), &uvue_files, None),
            "uniappx_vapor"
        );
    }
}
