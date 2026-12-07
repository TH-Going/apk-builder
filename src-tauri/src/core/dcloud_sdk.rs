use crate::error::{AppError, AppResult};
use crate::models::env::DcloudSdkInspection;
use crate::models::settings::DcloudSdkProfile;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use walkdir::WalkDir;

/// 传统 uni-app 官网文档要求的核心基础库前缀
const REQUIRED_BASE_PREFIXES: &[&str] = &[
    "lib.5plus.base-release",
    "android-gif-drawable",
    "uniapp-v8-release",
    "oaid_sdk",
    "breakpad-build-release",
];

/// uni-app x 核心基础库前缀（Vapor 与 VDOM 共有）
const REQUIRED_UNIAPPX_BASE_PREFIXES: &[&str] = &[
    "app-common-release",
    "app-runtime",
    "uts-runtime-release",
    "breakpad-build-release",
];

/// 在 SDK 目录中定位包含核心 AAR 的 libs 目录（兼容多种官方解压目录层级）
pub fn locate_sdk_libs_dir(sdk_root: &Path) -> Option<PathBuf> {
    for rel in [
        PathBuf::from("SDK").join("libs"),
        PathBuf::from("libs"),
        PathBuf::from("uniappx").join("libs"),
        PathBuf::from("app").join("libs"),
    ] {
        let p = sdk_root.join(rel);
        if p.exists() && p.is_dir() {
            return Some(p);
        }
    }
    for entry in WalkDir::new(sdk_root).max_depth(4).into_iter().flatten() {
        if entry.file_type().is_file() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("app-runtime")
                || name.starts_with("lib.5plus.base-release")
                || name.starts_with("uts-runtime-release")
            {
                return entry.path().parent().map(|p| p.to_path_buf());
            }
        }
    }
    None
}

/// 在 uni-app x 原生 SDK 中定位包含 uts-kotlin-gradle-plugin-*.jar 的 plugins 目录
pub fn locate_sdk_plugins_dir(sdk_root: &Path) -> Option<PathBuf> {
    for rel in [
        PathBuf::from("plugins"),
        PathBuf::from("SDK").join("plugins"),
    ] {
        let p = sdk_root.join(rel);
        if p.exists() && p.is_dir() {
            return Some(p);
        }
    }
    for entry in WalkDir::new(sdk_root).max_depth(4).into_iter().flatten() {
        if entry.file_type().is_file() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("uts-kotlin-gradle-plugin") && name.ends_with(".jar") {
                return entry.path().parent().map(|p| p.to_path_buf());
            }
        }
    }
    None
}

/// 扫描并校验用户指定的 DCloud 离线 SDK 解压目录（同时支持传统 uni-app 与 uni-app x Vapor/VDOM）
pub fn inspect_dcloud_sdk(sdk_root: &Path) -> AppResult<DcloudSdkInspection> {
    if !sdk_root.exists() || !sdk_root.is_dir() {
        return Err(AppError::invalid_input(
            format!("目录不存在: {}", sdk_root.display()),
            Some("请选择已解压的 DCloud Android 离线 SDK 根目录（支持 uni-app 与 uni-app x 原生 SDK）。".to_string()),
        ));
    }

    let libs_dir = locate_sdk_libs_dir(sdk_root).unwrap_or_else(|| sdk_root.join("SDK").join("libs"));
    let plugins_dir = locate_sdk_plugins_dir(sdk_root);

    let assets_data = if sdk_root.join("SDK").join("assets").join("data").exists() {
        sdk_root.join("SDK").join("assets").join("data")
    } else {
        sdk_root.join("assets").join("data")
    };

    let mut found_aars = Vec::new();
    if libs_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&libs_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".aar") || name.ends_with(".jar") {
                    found_aars.push(name);
                }
            }
        }
    }
    found_aars.sort();

    let mut found_plugins = Vec::new();
    if let Some(ref pdir) = plugins_dir {
        if let Ok(entries) = std::fs::read_dir(pdir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".jar") {
                    found_plugins.push(name);
                }
            }
        }
    }

    let folder_name = sdk_root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "DCloud-SDK".to_string());
    let folder_lower = folder_name.to_lowercase();

    // 自动判定 SDK 类型：uni-app x (Vapor / VDOM) vs 传统 uni-app
    let is_uniappx = found_aars
        .iter()
        .any(|n| n.to_lowercase().starts_with("app-runtime"))
        && found_aars
            .iter()
            .any(|n| n.to_lowercase().starts_with("uts-runtime-release"));

    let sdk_kind = if is_uniappx {
        let has_auto_register = found_plugins
            .iter()
            .any(|n| n.to_lowercase().starts_with("auto-register-gradle-plugin"));
        let has_ext_component = found_aars
            .iter()
            .any(|n| n.to_lowercase().starts_with("ext-component-release"));
        let has_vdom_framework = found_aars
            .iter()
            .any(|n| n.to_lowercase().starts_with("framework-release") || n.to_lowercase().starts_with("dcloud-layout-release"));

        if has_auto_register || has_ext_component || (folder_lower.contains("vapor") && !has_vdom_framework) {
            "uniappx_vapor"
        } else {
            "uniappx_vdom"
        }
    } else {
        "uniapp"
    };

    let mut missing_base_aars = Vec::new();
    let required_prefixes = if is_uniappx {
        REQUIRED_UNIAPPX_BASE_PREFIXES
    } else {
        REQUIRED_BASE_PREFIXES
    };
    for prefix in required_prefixes {
        let hit = found_aars
            .iter()
            .any(|name| name.to_lowercase().starts_with(prefix));
        if !hit {
            missing_base_aars.push(format!("{prefix}*.aar"));
        }
    }
    if is_uniappx && plugins_dir.is_none() {
        missing_base_aars.push("plugins/uts-kotlin-gradle-plugin-*.jar".to_string());
    }

    let has_assets_data = assets_data.exists();
    let has_integrate_template = sdk_root.join("HBuilder-Integrate-AS").exists();

    static RE_VER: OnceLock<Regex> = OnceLock::new();
    let re_ver = RE_VER.get_or_init(|| Regex::new(r"(\d+\.\d+)").unwrap());
    let ver_str = re_ver
        .captures(&folder_name)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "5.38".to_string());

    let ver_num: f32 = ver_str.parse().unwrap_or(5.38);
    let (compile_sdk, build_tools, gradle_ver, agp_ver, id_prefix, label) = match sdk_kind {
        "uniappx_vapor" => (
            36,
            "36.0.0",
            "9.2.1",
            "9.0.1",
            "sdk-ux-vapor",
            format!("uni-app x {ver_str} (Vapor)"),
        ),
        "uniappx_vdom" => (
            36,
            "36.0.0",
            "8.14.3",
            "8.12.0",
            "sdk-ux-vdom",
            format!("uni-app x {ver_str} (VDOM)"),
        ),
        _ => {
            if ver_num >= 4.81 {
                (
                    36,
                    "36.0.0",
                    "8.14.3",
                    "8.12.0",
                    "sdk",
                    format!("HBuilderX {ver_str} (16KB 适配版)"),
                )
            } else {
                (
                    35,
                    "35.0.0",
                    "8.7",
                    "8.5.2",
                    "sdk",
                    format!("HBuilderX {ver_str}"),
                )
            }
        }
    };

    let valid = if is_uniappx {
        missing_base_aars.is_empty()
    } else {
        missing_base_aars.is_empty() && has_assets_data
    };

    let required_java = if sdk_kind == "uniappx_vapor" {
        "temurin-21"
    } else {
        "temurin-17"
    };

    let profile = DcloudSdkProfile {
        id: format!("{id_prefix}-{}", ver_str.replace('.', "")),
        label,
        sdk_root: sdk_root.to_string_lossy().to_string(),
        template_id: format!("hx-{ver_str}"),
        sdk_kind: sdk_kind.to_string(),
        required_java: required_java.to_string(),
        default_compile_sdk: compile_sdk,
        default_build_tools: build_tools.to_string(),
        gradle_version: gradle_ver.to_string(),
        agp_version: agp_ver.to_string(),
        base_aars_count: found_aars.len(),
    };

    Ok(DcloudSdkInspection {
        valid,
        sdk_root: sdk_root.to_string_lossy().to_string(),
        suggested_profile: profile,
        found_aars,
        missing_base_aars,
        has_assets_data: if is_uniappx { true } else { has_assets_data },
        has_integrate_template,
    })
}

/// 从 DCloud CLI / HBuilderX / 离线 SDK 版本字符串中提取标准主次版本号（如 "4.81"、"5.23"、"4.57"）
pub fn parse_hbx_compiler_version(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    static RE_CLI: OnceLock<Regex> = OnceLock::new();
    static RE_STD: OnceLock<Regex> = OnceLock::new();

    // 1. DCloud CLI npm 编码格式：如 "3.0.0-4050720250325001" / "^3.0.0-alpha-4080120251120001"
    //    规则：5 位数字 M + mm + pp + 8位以上日期序列 -> 如 40507 => 4.57, 40801 => 4.81, 40008 => 4.08
    let re_cli = RE_CLI.get_or_init(|| Regex::new(r"(?:^|[-~^])(\d)(\d{2})(\d{2})\d{8,}").unwrap());
    if let Some(cap) = re_cli.captures(s) {
        let major: u32 = cap[1].parse().ok()?;
        let d2: u32 = cap[2].parse().ok()?;
        let d3: u32 = cap[3].parse().ok()?;
        if d2 < 10 && d3 < 10 {
            let minor = d2 * 10 + d3;
            return Some(format!("{major}.{minor:02}"));
        }
        return Some(format!("{major}.{d2}.{d3}"));
    }

    // 2. 标准 HBuilderX / SDK 版本格式：如 "Android-SDK@4.81.20251120" / "HBuilderX 5.23" / "2.34"
    let re_std = RE_STD.get_or_init(|| Regex::new(r"(?:^|[^0-9])(\d+\.\d{1,2})(?:[^0-9]|$)").unwrap());
    if let Some(cap) = re_std.captures(s) {
        return Some(cap[1].to_string());
    }

    None
}

/// 提取已登记 DCloud 离线 SDK 的目标 HBuilderX 版本号（优先从目录名识别，其次 template_id / label）
pub fn extract_sdk_version(sdk: &DcloudSdkProfile) -> Option<String> {
    let folder = Path::new(&sdk.sdk_root)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    parse_hbx_compiler_version(&folder)
        .or_else(|| parse_hbx_compiler_version(&sdk.template_id))
        .or_else(|| parse_hbx_compiler_version(&sdk.label))
}

/// 判断编译器版本与离线 SDK 版本是否对齐（规范化前两段主次版本后比对）
pub fn is_runtime_version_aligned(compiler_ver: &str, sdk_ver: &str) -> bool {
    let norm = |v: &str| -> String {
        let trimmed = v.trim();
        let mut parts = trimmed.split('.');
        match (parts.next(), parts.next()) {
            (Some(maj), Some(min)) => format!("{maj}.{min}"),
            _ => trimmed.to_string(),
        }
    };
    norm(compiler_ver) == norm(sdk_ver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hbx_compiler_version() {
        assert_eq!(
            parse_hbx_compiler_version("3.0.0-4050720250325001").as_deref(),
            Some("4.57")
        );
        assert_eq!(
            parse_hbx_compiler_version("^3.0.0-alpha-5020320260101001").as_deref(),
            Some("5.23")
        );
        assert_eq!(
            parse_hbx_compiler_version("3.0.0-4000820240501001").as_deref(),
            Some("4.08")
        );
        assert_eq!(
            parse_hbx_compiler_version("Android-SDK@4.81.20251120").as_deref(),
            Some("4.81")
        );
        assert_eq!(
            parse_hbx_compiler_version("Android-SDK@2.34").as_deref(),
            Some("2.34")
        );
        assert_eq!(
            parse_hbx_compiler_version("HBuilderX 4.29 (历史稳定版)").as_deref(),
            Some("4.29")
        );
        assert!(is_runtime_version_aligned("4.81", "4.81.20251120"));
        assert!(!is_runtime_version_aligned("5.23", "2.34"));
    }
}
