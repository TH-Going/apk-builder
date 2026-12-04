use crate::core::gradle_renderer::{interpolate_vars, render_gradle_files};
use crate::core::plugin_assembler::write_uniplugins_json;
use crate::core::xml_merger::render_xml_configs;
use crate::error::{AppError, AppResult};
use crate::models::project::ProjectConfig;
use crate::models::recipe::ModuleRecipe;
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use crate::utils::paths::{copy_dir_recursive, ensure_dir};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 基础必需 .aar 前缀列表
const BASE_AAR_PREFIXES: &[&str] = &[
    "lib.5plus.base-release",
    "android-gif-drawable",
    "uniapp-v8-release",
    "oaid_sdk",
    "breakpad-build-release",
];

/// 在持久化工作区执行差量同步与纯净重渲染（保留 .gradle 和 app/build 增量缓存）
pub fn sync_and_render_workspace<F>(
    workspace_dir: &Path,
    project: &ProjectConfig,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
    all_recipes: &[ModuleRecipe],
    uts_detected: &[String],
    use_custom_signing: bool,
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(&str, String),
{
    ensure_dir(workspace_dir)?;

    let sdk_root = PathBuf::from(&sdk.sdk_root);
    let sdk_libs_dir = if sdk_root.join("SDK").join("libs").exists() {
        sdk_root.join("SDK").join("libs")
    } else {
        sdk_root.join("libs")
    };
    let sdk_data_dir = if sdk_root.join("SDK").join("assets").join("data").exists() {
        sdk_root.join("SDK").join("assets").join("data")
    } else {
        sdk_root.join("assets").join("data")
    };

    // 1. 首次初始化时从 SDK 的 HBuilder-Integrate-AS 补齐 Gradle Wrapper（gradlew.bat + gradle/wrapper）
    if !workspace_dir.join("gradlew.bat").exists() {
        let integrate = sdk_root.join("HBuilder-Integrate-AS");
        if integrate.exists() {
            for f in ["gradlew", "gradlew.bat"] {
                if integrate.join(f).exists() {
                    let _ = std::fs::copy(integrate.join(f), workspace_dir.join(f));
                }
            }
            let wrapper_src = integrate.join("gradle").join("wrapper");
            if wrapper_src.exists() {
                copy_dir_recursive(
                    &wrapper_src,
                    &workspace_dir.join("gradle").join("wrapper"),
                    &[],
                )?;
            }
            on_log(
                "info",
                "  已从 DCloud SDK (HBuilder-Integrate-AS) 初始化 Gradle Wrapper".to_string(),
            );
        } else {
            on_log(
                "warn",
                "  未在 SDK 中找到 HBuilder-Integrate-AS 的 gradlew.bat，请确认 SDK 完整性或手动放入 Wrapper"
                    .to_string(),
            );
        }
    } else {
        on_log(
            "info",
            format!(
                "  复用持久化工作区 {}（保留 .gradle 与 app/build 增量缓存）",
                workspace_dir.display()
            ),
        );
    }

    // 收集激活的三方配方
    let mut active_recipes: Vec<(&ModuleRecipe, &HashMap<String, String>)> = Vec::new();
    for recipe in all_recipes {
        if let Some(state) = project.enabled_recipes.get(&recipe.id) {
            if state.enabled {
                active_recipes.push((recipe, &state.params));
            }
        }
    }

    let uts_enabled = match project.uts.mode.as_str() {
        "force" => true,
        "disable" => false,
        _ => !uts_detected.is_empty(),
    };

    // 2. 清空并重建 app/libs（防止模块开关残留脏 aar）
    let app_libs = workspace_dir.join("app").join("libs");
    if app_libs.exists() {
        std::fs::remove_dir_all(&app_libs)?;
    }
    ensure_dir(&app_libs)?;

    if !sdk_libs_dir.exists() {
        return Err(AppError::not_found(format!(
            "DCloud 离线 SDK libs 目录不存在: {}",
            sdk_libs_dir.display()
        )));
    }

    let mut copied_libs = 0usize;
    let sdk_entries: Vec<PathBuf> = std::fs::read_dir(&sdk_libs_dir)?
        .flatten()
        .map(|e| e.path())
        .collect();

    // 拷贝基础库
    for file in &sdk_entries {
        let name = file
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let lower = name.to_lowercase();

        let is_base = BASE_AAR_PREFIXES.iter().any(|p| lower.starts_with(p));
        let is_install_apk = lower.starts_with("install-apk-release") && !project.google_play_compliant;
        let is_debug_server =
            lower.starts_with("debug-server-release") && project.build_type == "custom_base";
        let is_uts_base = lower.starts_with("utsplugin-release") && uts_enabled;

        if is_base || is_install_apk || is_debug_server || is_uts_base {
            std::fs::copy(file, app_libs.join(&name))?;
            copied_libs += 1;
        }
    }

    // 拷贝激活配方声明的 sdk_libs
    for (recipe, _) in &active_recipes {
        for lib_name in &recipe.sdk_libs {
            let src = sdk_libs_dir.join(lib_name);
            if src.exists() {
                std::fs::copy(&src, app_libs.join(lib_name))?;
                copied_libs += 1;
            } else {
                on_log(
                    "warn",
                    format!("  配方「{}」声明的库在 SDK 中未找到: {lib_name}", recipe.name),
                );
            }
        }
    }

    // 拷贝自研 Android 原生 .aar
    for plugin in &project.native_plugins {
        let p = Path::new(&plugin.aar_path);
        if p.exists() {
            if let Some(fname) = p.file_name() {
                std::fs::copy(p, app_libs.join(fname))?;
                copied_libs += 1;
            }
        } else {
            on_log(
                "warn",
                format!("  自研原生插件 AAR 不存在，跳过: {}", plugin.aar_path),
            );
        }
    }
    on_log(
        "info",
        format!(
            "  已重新装配 app/libs（共 {copied_libs} 个库{}）",
            if uts_enabled { "，含 UTS 底座" } else { "" }
        ),
    );

    // 3. 同步 SDK/assets/data -> app/src/main/assets/data
    let app_main_dir = workspace_dir.join("app").join("src").join("main");
    let target_data_dir = app_main_dir.join("assets").join("data");
    if target_data_dir.exists() {
        std::fs::remove_dir_all(&target_data_dir)?;
    }
    if sdk_data_dir.exists() {
        copy_dir_recursive(&sdk_data_dir, &target_data_dir, &[])?;
    } else {
        ensure_dir(&target_data_dir)?;
    }

    // 4. 清理并生成配方所需的包名 Java 源码（如微信 wxapi 回调 Activity）
    let java_dir = app_main_dir.join("java");
    if java_dir.exists() {
        std::fs::remove_dir_all(&java_dir)?;
    }
    let pkg_dir = java_dir.join(project.application_id.trim().replace('.', "\\"));
    for (recipe, params) in &active_recipes {
        for gen in &recipe.generated_sources {
            let target = pkg_dir.join(&gen.target_subpath);
            if let Some(parent) = target.parent() {
                ensure_dir(parent)?;
            }
            let code = interpolate_vars(&gen.content, project, params);
            std::fs::write(&target, code)?;
            on_log(
                "info",
                format!(
                    "  已按当前包名自动生成源码: {}/{}",
                    project.application_id.trim(),
                    gen.target_subpath
                ),
            );
        }
    }

    // 5. 纯净重渲染全部 Gradle 与 XML 配置文件
    render_gradle_files(
        workspace_dir,
        project,
        settings,
        sdk,
        &active_recipes,
        uts_enabled,
        use_custom_signing,
    )?;
    render_xml_configs(&app_main_dir, project, &active_recipes)?;
    write_uniplugins_json(&app_main_dir.join("assets"), &project.native_plugins)?;

    on_log(
        "info",
        format!(
            "  已完成 Gradle / AndroidManifest.xml / dcloud_control.xml / dcloud_properties.xml 纯净重渲染（激活配方 {} 个）",
            active_recipes.len()
        ),
    );
    Ok(())
}
