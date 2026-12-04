use crate::error::{AppError, AppResult};
use serde::{de::DeserializeOwned, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// 获取默认的配置根目录（存储 settings.json 的轻量引导位置）
pub fn bootstrap_config_dir() -> PathBuf {
    if let Some(cfg) = dirs::config_dir() {
        return cfg.join("apk-builder");
    }
    PathBuf::from("D:\\apk-builder-data\\config")
}

/// 兼容旧品牌目录（AndroidBundle -> apk-builder 自动平滑迁移 settings.json）
pub fn settings_file_path() -> PathBuf {
    let target = bootstrap_config_dir().join("settings.json");
    if !target.exists() {
        if let Some(cfg) = dirs::config_dir() {
            let legacy = cfg.join("AndroidBundle").join("settings.json");
            if legacy.exists() {
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::copy(&legacy, &target);
            }
        }
    }
    target
}

fn is_dev_target_dir(dir: &Path) -> bool {
    let lower = dir.to_string_lossy().to_lowercase();
    lower.contains("\\target\\debug")
        || lower.contains("\\target\\release")
        || lower.contains("/target/debug")
        || lower.contains("/target/release")
}

fn try_prepare_writable_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".apk_builder_write_probe");
    if fs::write(&probe, b"ok").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// 默认数据根目录：优先使用应用安装目录根目录下的 `cache` 文件夹（如 D:\App\apk-builder\cache），
/// 若处于开发态或安装目录受权限限制不可写，则自动回落至用户数据目录。
pub fn default_data_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(install_dir) = exe.parent() {
            if !is_dev_target_dir(install_dir) {
                let install_cache = install_dir.join("cache");
                if try_prepare_writable_dir(&install_cache) {
                    return install_cache;
                }
            }
        }
    }

    let legacy_d = Path::new("D:\\AndroidBundlerData");
    if legacy_d.exists() {
        return legacy_d.to_path_buf();
    }
    if let Some(local) = dirs::data_local_dir() {
        let fallback = local.join("apk-builder").join("cache");
        let _ = fs::create_dir_all(&fallback);
        return fallback;
    }
    PathBuf::from("./cache")
}

pub fn ensure_dir(path: &Path) -> AppResult<()> {
    if !path.exists() {
        fs::create_dir_all(path)?;
    }
    Ok(())
}

pub fn read_json_file<T: DeserializeOwned>(path: &Path) -> AppResult<T> {
    let content = fs::read_to_string(path)?;
    let parsed = serde_json::from_str(&content)?;
    Ok(parsed)
}

pub fn write_json_file<T: Serialize>(path: &Path, data: &T) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let content = serde_json::to_string_pretty(data)?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, content)?;
    fs::rename(&tmp_path, path).or_else(|_| {
        // Windows 覆盖已存在文件时 rename 可能报已存在，回退直接覆盖
        fs::copy(&tmp_path, path)?;
        let _ = fs::remove_file(&tmp_path);
        Ok::<(), std::io::Error>(())
    })?;
    Ok(())
}

/// 递归拷贝目录，可跳过指定子目录名
pub fn copy_dir_recursive(src: &Path, dst: &Path, skip_names: &[&str]) -> AppResult<()> {
    ensure_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if skip_names.iter().any(|s| *s == name_str) {
            continue;
        }
        let target = dst.join(&name);
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target, skip_names)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// 清洗 Windows 非法文件名字符
pub fn sanitize_filename(name: &str) -> String {
    let invalid = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    name.chars()
        .map(|c| if invalid.contains(&c) { '_' } else { c })
        .collect()
}

/// 安全解析含注释的 JSONC 文件（用于 HBuilderX / uni-app 的 manifest.json）
pub fn parse_jsonc_str(raw: &str) -> AppResult<serde_json::Value> {
    let cleaned = raw.trim_start_matches('\u{feff}');
    let stripped = json_comments::StripComments::new(cleaned.as_bytes());
    let val: serde_json::Value = serde_json::from_reader(stripped).map_err(|e| {
        AppError::coded(
            "MANIFEST_PARSE_ERROR",
            format!("解析 JSONC 文件失败: {e}"),
            Some("请检查 manifest.json 是否存在多余逗号或语法错误。".to_string()),
            Some(e.to_string()),
        )
    })?;
    Ok(val)
}
