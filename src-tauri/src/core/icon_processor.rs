use crate::error::{AppError, AppResult};
use crate::models::project::IconConfig;
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::UNIX_EPOCH;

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

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileFingerprint {
    path: String,
    size: u64,
    mtime_nanos: u128,
    extra_flag: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct IconCacheManifest {
    icon: Option<FileFingerprint>,
    push: Option<FileFingerprint>,
    splash: Option<FileFingerprint>,
}

fn compute_fingerprint(path_str: &str, extra_flag: bool) -> Option<FileFingerprint> {
    let trimmed = path_str.trim();
    if trimmed.is_empty() {
        return None;
    }
    let meta = std::fs::metadata(trimmed).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(FileFingerprint {
        path: trimmed.to_string(),
        size: meta.len(),
        mtime_nanos,
        extra_flag,
    })
}

fn icon_outputs_exist(res_dir: &Path, filename: &str, check_default: bool) -> bool {
    let densities_ok = ICON_DENSITIES
        .iter()
        .all(|(folder, _)| res_dir.join(folder).join(filename).exists());
    if !densities_ok {
        return false;
    }
    if check_default {
        res_dir.join("drawable").join(filename).exists()
    } else {
        true
    }
}

fn splash_outputs_exist(res_dir: &Path, is_nine: bool) -> bool {
    if is_nine {
        res_dir.join("drawable").join("splash.9.png").exists()
    } else {
        SPLASH_DENSITIES
            .iter()
            .all(|(folder, _, _)| res_dir.join(folder).join("splash.png").exists())
    }
}

/// 按 Android 屏幕密度批量切图输出 icon.png / push.png / splash.png
/// 内置源图指纹缓存（未变化直接 0ms 跳过，保护 AAPT2 增量缓存）与多线程并行缩放
pub fn process_icons<F>(icons: &IconConfig, res_dir: &Path, mut on_log: F) -> AppResult<()>
where
    F: FnMut(&str, String),
{
    let cache_path = res_dir.join(".icon-fingerprint.json");
    let mut cache: IconCacheManifest = if cache_path.exists() {
        read_json_file(&cache_path).unwrap_or_default()
    } else {
        IconCacheManifest::default()
    };
    let mut cache_dirty = false;

    // 1. 应用图标 icon.png
    if !icons.icon_path.trim().is_empty() {
        let src = Path::new(icons.icon_path.trim());
        let fp = compute_fingerprint(&icons.icon_path, false);
        if src.exists() {
            if fp.is_some() && cache.icon == fp && icon_outputs_exist(res_dir, "icon.png", true) {
                on_log(
                    "info",
                    "  icon.png -> 源图未变化，命中缓存跳过切图（保留 AAPT2 增量缓存）".to_string(),
                );
            } else {
                let img = image::open(src).map_err(|e| {
                    AppError::coded(
                        "ICON_READ_ERROR",
                        format!("读取应用图标失败: {e}"),
                        Some("请确认图标为有效的 PNG/JPG 图片文件。".to_string()),
                        None,
                    )
                })?;

                let mut targets: Vec<(&str, u32)> = ICON_DENSITIES.to_vec();
                targets.push(("drawable", 144));
                for (folder, _) in &targets {
                    ensure_dir(&res_dir.join(folder))?;
                }

                // 多线程并行缩放各密度图标
                let img_ref = &img;
                let results: Vec<AppResult<()>> = std::thread::scope(|s| {
                    let handles: Vec<_> = targets
                        .into_iter()
                        .map(|(folder, size)| {
                            let out = res_dir.join(folder).join("icon.png");
                            s.spawn(move || -> AppResult<()> {
                                let resized = img_ref.resize_exact(size, size, FilterType::CatmullRom);
                                resized.save(&out).map_err(|e| {
                                    AppError::coded("ICON_SAVE_ERROR", e.to_string(), None, None)
                                })
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| {
                            h.join().unwrap_or_else(|_| {
                                Err(AppError::coded("ICON_SAVE_ERROR", "切图线程异常", None, None))
                            })
                        })
                        .collect()
                });
                for r in results {
                    r?;
                }

                cache.icon = fp;
                cache_dirty = true;
                on_log(
                    "info",
                    "  icon.png -> 已并行生成 ldpi(36)/mdpi(48)/hdpi(72)/xhdpi(96)/xxhdpi(144)".to_string(),
                );
            }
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
        let fp = compute_fingerprint(&icons.push_path, false);
        if src.exists() {
            if fp.is_some() && cache.push == fp && icon_outputs_exist(res_dir, "push.png", false) {
                on_log("info", "  push.png -> 源图未变化，命中缓存跳过切图".to_string());
            } else if let Ok(img) = image::open(src) {
                for (folder, _) in ICON_DENSITIES {
                    ensure_dir(&res_dir.join(folder))?;
                }
                let img_ref = &img;
                std::thread::scope(|s| {
                    for (folder, size) in ICON_DENSITIES {
                        let out = res_dir.join(folder).join("push.png");
                        s.spawn(move || {
                            let _ = img_ref
                                .resize_exact(*size, *size, FilterType::CatmullRom)
                                .save(&out);
                        });
                    }
                });
                cache.push = fp;
                cache_dirty = true;
                on_log("info", "  push.png -> 已并行生成多密度推送图标".to_string());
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
            let fp = compute_fingerprint(&icons.splash_path, is_nine);

            if fp.is_some() && cache.splash == fp && splash_outputs_exist(res_dir, is_nine) {
                on_log("info", "  splash -> 源图未变化，命中缓存跳过切图".to_string());
            } else {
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
                    for (folder, _, _) in SPLASH_DENSITIES {
                        ensure_dir(&res_dir.join(folder))?;
                    }
                    let img_ref = &img;
                    std::thread::scope(|s| {
                        for (folder, w, h) in SPLASH_DENSITIES {
                            let out = res_dir.join(folder).join("splash.png");
                            s.spawn(move || {
                                let _ = img_ref
                                    .resize_to_fill(*w, *h, FilterType::Triangle)
                                    .save(&out);
                            });
                        }
                    });
                    on_log(
                        "info",
                        "  splash.png -> 已并行生成 hdpi/xhdpi/xxhdpi 启动图".to_string(),
                    );
                }
                cache.splash = fp;
                cache_dirty = true;
            }
        }
    }

    if cache_dirty {
        let _ = write_json_file(&cache_path, &cache);
    }

    Ok(())
}
