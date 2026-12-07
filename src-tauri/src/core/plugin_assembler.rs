use crate::error::{AppError, AppResult};
use crate::models::project::NativePluginItem;
use crate::models::recipe::AarInspectionResult;
use crate::utils::paths::{ensure_dir, write_if_changed};
use regex::Regex;
use serde_json::json;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

/// 解析本地自研 .aar 文件（ZIP 结构），提取 AndroidManifest.xml 权限与候选类名
pub fn inspect_aar(aar_path: &Path) -> AppResult<AarInspectionResult> {
    if !aar_path.exists() || !aar_path.is_file() {
        return Err(AppError::not_found(format!(
            "AAR 文件不存在: {}",
            aar_path.display()
        )));
    }

    let file = File::open(aar_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        AppError::coded(
            "AAR_INVALID",
            format!("无法解析 AAR 压缩包: {e}"),
            Some("请确认选择的是有效的 Android .aar 文件。".to_string()),
            None,
        )
    })?;

    let mut package_name = None;
    let mut permissions = Vec::new();
    let mut candidate_classes = Vec::new();

    if let Ok(mut manifest_entry) = archive.by_name("AndroidManifest.xml") {
        let mut text = String::new();
        let _ = manifest_entry.read_to_string(&mut text);

        static RE_PKG: OnceLock<Regex> = OnceLock::new();
        static RE_PERM: OnceLock<Regex> = OnceLock::new();

        let re_pkg = RE_PKG.get_or_init(|| Regex::new(r#"package\s*=\s*"([^"]+)""#).unwrap());
        if let Some(cap) = re_pkg.captures(&text) {
            package_name = Some(cap[1].to_string());
        }

        let re_perm = RE_PERM.get_or_init(|| {
            Regex::new(r#"uses-permission[^>]+android:name\s*=\s*"([^"]+)""#).unwrap()
        });
        for cap in re_perm.captures_iter(&text) {
            let p = cap[1].to_string();
            if !permissions.contains(&p) {
                permissions.push(p);
            }
        }
    }

    // 尝试从 classes.jar 扫描可能的 UniModule / UniComponent 类名
    if let Ok(mut jar_entry) = archive.by_name("classes.jar") {
        let mut jar_bytes = Vec::new();
        if jar_entry.read_to_end(&mut jar_bytes).is_ok() {
            if let Ok(mut jar) = zip::ZipArchive::new(std::io::Cursor::new(jar_bytes)) {
                for i in 0..jar.len() {
                    if let Ok(entry) = jar.by_index(i) {
                        let name = entry.name();
                        if name.ends_with(".class") && !name.contains('$') {
                            let lower = name.to_lowercase();
                            if lower.contains("module")
                                || lower.contains("plugin")
                                || lower.contains("component")
                                || lower.contains("proxy")
                            {
                                let cls = name
                                    .trim_end_matches(".class")
                                    .replace('/', ".");
                                candidate_classes.push(cls);
                                if candidate_classes.len() >= 15 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(AarInspectionResult {
        aar_path: aar_path.to_string_lossy().to_string(),
        file_name: aar_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        package_name,
        permissions,
        candidate_classes,
    })
}

/// 生成标准 assets/dcloud_uniplugins.json 注册表
pub fn write_uniplugins_json(assets_dir: &Path, plugins: &[NativePluginItem]) -> AppResult<()> {
    let target = assets_dir.join("dcloud_uniplugins.json");
    if plugins.is_empty() {
        if target.exists() {
            let _ = std::fs::remove_file(target);
        }
        return Ok(());
    }

    ensure_dir(assets_dir)?;
    let native_list: Vec<serde_json::Value> = plugins
        .iter()
        .map(|p| {
            let mut obj = json!({
                "plugins": [
                    {
                        "type": p.plugin_type,
                        "name": p.name,
                        "class": p.class_name
                    }
                ]
            });
            if !p.hooks_class.trim().is_empty() {
                obj["hooksClass"] = json!(p.hooks_class.trim());
            }
            obj
        })
        .collect();

    let doc = json!({ "nativePlugins": native_list });
    write_if_changed(&target, serde_json::to_string_pretty(&doc)?)?;
    Ok(())
}
