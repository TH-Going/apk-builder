use crate::error::AppResult;
use crate::models::project::IconConfig;
use crate::utils::paths::ensure_dir;
use image::imageops::FilterType;
use std::path::Path;

const ICON_DENSITIES: &[(&str, u32)] = &[
    ("drawable-ldpi", 36),
    ("drawable-mdpi", 48),
    ("drawable-hdpi", 72),
    ("drawable-xhdpi", 96),
    ("drawable-xxhdpi", 144),
];

const SPLASH_DENSITIES: &[(&str, u32, u32)] = &[
    ("drawable-hdpi", 480, 800),
    ("drawable-xhdpi", 720, 1280),
    ("drawable-xxhdpi", 1080, 1920),
];

/// 按 Android 屏幕密度批量切图输出 icon.png / push.png / splash.png（对 .9.png 原样透传）
pub fn process_icons<F>(icons: &IconConfig, res_dir: &Path, mut on_log: F) -> AppResult<()>
where
    F: FnMut(&str, String),
{
    // 1. 应用图标 icon.png
    if !icons.icon_path.trim().is_empty() {
        let src = Path::new(icons.icon_path.trim());
        if src.exists() {
            let img = image::open(src).map_err(|e| {
                crate::error::AppError::coded(
                    "ICON_READ_ERROR",
                    format!("读取应用图标失败: {e}"),
                    Some("请确认图标为有效的 PNG/JPG 图片文件。".to_string()),
                    None,
                )
            })?;
            for (folder, size) in ICON_DENSITIES {
                let dir = res_dir.join(folder);
                ensure_dir(&dir)?;
                let resized = img.resize_exact(*size, *size, FilterType::Lanczos3);
                resized.save(dir.join("icon.png")).map_err(|e| {
                    crate::error::AppError::coded("ICON_SAVE_ERROR", e.to_string(), None, None)
                })?;
            }
            // 同时输出默认 drawable/icon.png
            let def_dir = res_dir.join("drawable");
            ensure_dir(&def_dir)?;
            img.resize_exact(144, 144, FilterType::Lanczos3)
                .save(def_dir.join("icon.png"))
                .map_err(|e| {
                    crate::error::AppError::coded("ICON_SAVE_ERROR", e.to_string(), None, None)
                })?;
            on_log(
                "info",
                "  icon.png -> 已生成 ldpi(36)/mdpi(48)/hdpi(72)/xhdpi(96)/xxhdpi(144)".to_string(),
            );
        } else {
            on_log(
                "warn",
                format!("  未找到配置的 icon 文件，跳过切图: {}", src.display()),
            );
        }
    }

    // 2. 推送消息图标 push.png
    if !icons.push_path.trim().is_empty() {
        let src = Path::new(icons.push_path.trim());
        if src.exists() {
            if let Ok(img) = image::open(src) {
                for (folder, size) in ICON_DENSITIES {
                    let dir = res_dir.join(folder);
                    ensure_dir(&dir)?;
                    let _ = img
                        .resize_exact(*size, *size, FilterType::Lanczos3)
                        .save(dir.join("push.png"));
                }
                on_log("info", "  push.png -> 已生成多密度推送图标".to_string());
            }
        }
    }

    // 3. 启动图 splash.png / splash.9.png
    if !icons.splash_path.trim().is_empty() {
        let src = Path::new(icons.splash_path.trim());
        if src.exists() {
            let is_nine = icons.splash_is_nine_patch
                || src
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase().ends_with(".9.png"))
                    .unwrap_or(false);

            // 清理旧的 splash 避免 .png 和 .9.png 同名冲突导致 AAPT 报错
            for (folder, _, _) in SPLASH_DENSITIES {
                let d = res_dir.join(folder);
                let _ = std::fs::remove_file(d.join("splash.png"));
                let _ = std::fs::remove_file(d.join("splash.9.png"));
            }
            let def_dir = res_dir.join("drawable");
            let _ = std::fs::remove_file(def_dir.join("splash.png"));
            let _ = std::fs::remove_file(def_dir.join("splash.9.png"));

            if is_nine {
                ensure_dir(&def_dir)?;
                std::fs::copy(src, def_dir.join("splash.9.png"))?;
                on_log(
                    "info",
                    "  splash.9.png -> 已检测到点九图，原样透传保留拉伸信息并清理冲突普通 PNG"
                        .to_string(),
                );
            } else if let Ok(img) = image::open(src) {
                for (folder, w, h) in SPLASH_DENSITIES {
                    let dir = res_dir.join(folder);
                    ensure_dir(&dir)?;
                    let _ = img
                        .resize_to_fill(*w, *h, FilterType::Lanczos3)
                        .save(dir.join("splash.png"));
                }
                on_log(
                    "info",
                    "  splash.png -> 已生成 hdpi/xhdpi/xxhdpi 启动图".to_string(),
                );
            }
        }
    }

    Ok(())
}
