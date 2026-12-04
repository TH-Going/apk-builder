use crate::error::{AppError, AppResult};
use crate::models::build::BuildArtifactResult;
use crate::models::project::ProjectConfig;
use crate::models::settings::GlobalSettings;
use crate::utils::paths::{ensure_dir, sanitize_filename};
use chrono::Local;
use std::path::{Path, PathBuf};

/// 渲染 APK 规范文件名（不含目录）
pub fn render_apk_filename(template: &str, project: &ProjectConfig) -> String {
    let now = Local::now();
    let date_str = now.format("%Y%m%d").to_string();
    let ts_str = now.format("%Y%m%d_%H%M%S").to_string();
    let base = if template.trim().is_empty() {
        "{appName}_v{versionName}_{date}"
    } else {
        template
    };

    let replaced = base
        .replace("{appName}", &project.app_name)
        .replace("{appId}", &project.app_id)
        .replace("{applicationId}", &project.application_id)
        .replace("{versionName}", &project.version_name)
        .replace("{versionCode}", &project.version_code.to_string())
        .replace("{buildType}", &project.build_type)
        .replace("{date}", &date_str)
        .replace("{timestamp}", &ts_str);

    let clean = sanitize_filename(&replaced);
    if clean.to_lowercase().ends_with(".apk") {
        clean
    } else {
        format!("{clean}.apk")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

/// 定位构建产物并按规范命名归档到输出目录
pub fn archive_apk(
    workspace_dir: &Path,
    project: &ProjectConfig,
    settings: &GlobalSettings,
    duration_ms: u64,
) -> AppResult<BuildArtifactResult> {
    let variant = if project.build_type == "debug" {
        "debug"
    } else {
        "release"
    };
    let apk_dir = workspace_dir
        .join("app")
        .join("build")
        .join("outputs")
        .join("apk")
        .join(variant);

    let src_apk = find_first_apk(&apk_dir).ok_or_else(|| {
        AppError::not_found(format!(
            "构建完成但未在 {} 中找到生成的 .apk 文件",
            apk_dir.display()
        ))
    })?;

    let output_dir = project
        .output_dir_override
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&settings.default_output_dir));
    ensure_dir(&output_dir)?;

    let desired_name = render_apk_filename(&settings.apk_name_template, project);
    let dst_path = resolve_non_conflicting_path(&output_dir, &desired_name);
    std::fs::copy(&src_apk, &dst_path)?;

    let size_bytes = std::fs::metadata(&dst_path)?.len();
    let final_name = dst_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or(desired_name);

    Ok(BuildArtifactResult {
        file_name: final_name,
        full_path: dst_path.to_string_lossy().to_string(),
        size_bytes,
        size_human: format_bytes(size_bytes),
        version: format!("v{} ({})", project.version_name, project.version_code),
        build_type: project.build_type.clone(),
        duration_ms,
        finished_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
    })
}

fn find_first_apk(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .map(|e| e.eq_ignore_ascii_case("apk"))
                .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

fn resolve_non_conflicting_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let stem = filename.trim_end_matches(".apk");
    for i in 1..999 {
        let next = dir.join(format!("{stem}_{i}.apk"));
        if !next.exists() {
            return next;
        }
    }
    candidate
}
