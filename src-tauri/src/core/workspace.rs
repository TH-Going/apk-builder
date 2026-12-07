use crate::core::gradle_renderer::{interpolate_vars, render_gradle_files};
use crate::core::plugin_assembler::write_uniplugins_json;
use crate::core::xml_merger::render_xml_configs;
use crate::error::{AppError, AppResult};
use crate::models::project::ProjectConfig;
use crate::models::recipe::ModuleRecipe;
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use crate::utils::paths::{
    copy_dir_recursive, ensure_dir, render_optimized_gradle_properties, sync_dir_incremental,
    sync_files_map_incremental, sync_gradle_wrapper_properties, write_if_changed,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 基础必需 .aar 前缀列表
const BASE_AAR_PREFIXES: &[&str] = &[
    "lib.5plus.base-release",
    "android-gif-drawable",
    "uniapp-v8-release",
    "oaid_sdk",
    "breakpad-build-release",
];

/// 快速预初始化传统 uni-app 工作区 Gradle Wrapper 与 `gradle.properties`，
/// 供 Stage 1 前端无头编译期间并发预热匹配的 Gradle Daemon
pub fn preinit_gradle_wrapper_and_props(
    workspace_dir: &Path,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
) -> AppResult<bool> {
    ensure_dir(workspace_dir)?;
    let sdk_root = PathBuf::from(&sdk.sdk_root);
    let wrapper_jar_ok = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.jar")
        .exists();
    if !workspace_dir.join("gradlew.bat").exists() || !wrapper_jar_ok {
        let integrate = sdk_root.join("HBuilder-Integrate-AS");
        if integrate.exists() {
            for f in ["gradlew", "gradlew.bat"] {
                if integrate.join(f).exists() {
                    let _ = std::fs::copy(integrate.join(f), workspace_dir.join(f));
                }
            }
            let wrapper_src = integrate.join("gradle").join("wrapper");
            if wrapper_src.exists() {
                let _ = copy_dir_recursive(
                    &wrapper_src,
                    &workspace_dir.join("gradle").join("wrapper"),
                    &[],
                );
            }
        }
    }
    if !workspace_dir.join("gradlew.bat").exists()
        || !workspace_dir
            .join("gradle")
            .join("wrapper")
            .join("gradle-wrapper.jar")
            .exists()
    {
        return Ok(false);
    }

    sync_gradle_wrapper_properties(
        workspace_dir,
        &sdk.gradle_version,
        settings.network.use_gradle_mirror,
    )?;
    let gradle_props = render_optimized_gradle_properties(true, false);
    write_if_changed(&workspace_dir.join("gradle.properties"), gradle_props)?;
    Ok(true)
}

/// 在持久化工作区执行差量同步与纯净重渲染（保留 .gradle、app/build 与未变更文件时间戳）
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

    // 1. 首次初始化时从 SDK 的 HBuilder-Integrate-AS 补齐 Gradle Wrapper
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

    if !sdk_libs_dir.exists() {
        return Err(AppError::not_found(format!(
            "DCloud 离线 SDK libs 目录不存在: {}",
            sdk_libs_dir.display()
        )));
    }

    // 2. 差量硬链接/同步 app/libs（零冗余拷贝、保留未变更 AAR mtime）
    let app_libs = workspace_dir.join("app").join("libs");
    let mut desired_libs: BTreeMap<String, PathBuf> = BTreeMap::new();

    for entry in std::fs::read_dir(&sdk_libs_dir)?.flatten() {
        let file = entry.path();
        if !file.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();

        let is_base = BASE_AAR_PREFIXES.iter().any(|p| lower.starts_with(p));
        let is_install_apk =
            lower.starts_with("install-apk-release") && !project.google_play_compliant;
        let is_debug_server =
            lower.starts_with("debug-server-release") && project.build_type == "custom_base";
        let is_uts_base = lower.starts_with("utsplugin-release") && uts_enabled;

        if is_base || is_install_apk || is_debug_server || is_uts_base {
            desired_libs.insert(name, file);
        }
    }

    for (recipe, _) in &active_recipes {
        for lib_name in &recipe.sdk_libs {
            let src = sdk_libs_dir.join(lib_name);
            if src.exists() {
                desired_libs.insert(lib_name.clone(), src);
            } else {
                on_log(
                    "warn",
                    format!("  配方「{}」声明的库在 SDK 中未找到: {lib_name}", recipe.name),
                );
            }
        }
    }

    for plugin in &project.native_plugins {
        let p = Path::new(&plugin.aar_path);
        if p.exists() {
            if let Some(fname) = p.file_name().map(|s| s.to_string_lossy().to_string()) {
                desired_libs.insert(fname, p.to_path_buf());
            }
        } else {
            on_log(
                "warn",
                format!("  自研原生插件 AAR 不存在，跳过: {}", plugin.aar_path),
            );
        }
    }

    let lib_stats = sync_files_map_incremental(&desired_libs, &app_libs, true)?;
    on_log(
        "info",
        format!(
            "  差量装配 app/libs（共 {} 个库{}：更新 {} / 命中缓存 {} / 清理 {}）",
            desired_libs.len(),
            if uts_enabled { "，含 UTS 底座" } else { "" },
            lib_stats.updated,
            lib_stats.skipped,
            lib_stats.removed
        ),
    );

    // 3. 差量同步 SDK/assets/data -> app/src/main/assets/data（排除 dcloud_control.xml 与 dcloud_properties.xml，由 xml_merger 精确合并）
    let app_main_dir = workspace_dir.join("app").join("src").join("main");
    let target_data_dir = app_main_dir.join("assets").join("data");
    if sdk_data_dir.exists() {
        sync_dir_incremental(
            &sdk_data_dir,
            &target_data_dir,
            &["dcloud_control.xml", "dcloud_properties.xml"],
            false,
        )?;
    } else {
        ensure_dir(&target_data_dir)?;
    }

    // 4. 差量生成配方所需的包名 Java 源码（仅当内容变化时写盘，并清理过期的生成源码）
    let java_dir = app_main_dir.join("java");
    let pkg_dir = java_dir.join(project.application_id.trim().replace('.', "\\"));
    let mut expected_java_files: HashSet<PathBuf> = HashSet::new();

    for (recipe, params) in &active_recipes {
        for gen in &recipe.generated_sources {
            let target = pkg_dir.join(&gen.target_subpath);
            let code = interpolate_vars(&gen.content, project, params);
            let changed = write_if_changed(&target, code)?;
            expected_java_files.insert(target);
            if changed {
                on_log(
                    "info",
                    format!(
                        "  已按当前包名生成源码: {}/{}",
                        project.application_id.trim(),
                        gen.target_subpath
                    ),
                );
            }
        }
    }
    if expected_java_files.is_empty() {
        if java_dir.exists() {
            let _ = std::fs::remove_dir_all(&java_dir);
        }
    } else if java_dir.exists() {
        prune_unexpected_files(&java_dir, &expected_java_files);
    }

    // 5. 纯净差量重渲染 Gradle 与 XML 配置文件（内容未变不修改 mtime）
    let sdk_props_src = sdk_data_dir.join("dcloud_properties.xml");
    render_gradle_files(
        workspace_dir,
        project,
        settings,
        sdk,
        &active_recipes,
        uts_enabled,
        use_custom_signing,
    )?;
    render_xml_configs(
        &app_main_dir,
        project,
        &active_recipes,
        sdk_props_src.exists().then_some(sdk_props_src.as_path()),
    )?;
    write_uniplugins_json(&app_main_dir.join("assets"), &project.native_plugins)?;

    on_log(
        "info",
        format!(
            "  已完成 Gradle / AndroidManifest.xml / dcloud_control.xml / dcloud_properties.xml 差量渲染（激活配方 {} 个）",
            active_recipes.len()
        ),
    );
    Ok(())
}

fn prune_unexpected_files(root: &Path, expected: &HashSet<PathBuf>) {
    let mut dirs_to_check = Vec::new();
    for entry in walkdir::WalkDir::new(root).contents_first(true).into_iter().flatten() {
        let p = entry.path().to_path_buf();
        if entry.file_type().is_file() {
            if !expected.contains(&p) {
                let _ = std::fs::remove_file(&p);
            }
        } else if entry.file_type().is_dir() && p != root {
            dirs_to_check.push(p);
        }
    }
    for d in dirs_to_check {
        let _ = std::fs::remove_dir(&d);
    }
}
