use crate::error::{AppError, AppResult};
use crate::models::env::DefenderExclusionStatus;
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use serde::Deserialize;
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(windows)]
#[derive(Debug, Deserialize)]
struct MpPreferenceDto {
    disabled: bool,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    is_admin: bool,
}

/// 规范化 Windows 路径用于目录覆盖对比（小写、统一反斜杠、保留盘符根反斜杠）
pub(crate) fn normalize_win_path(path: &str) -> String {
    let mut s = path.trim().replace('/', "\\").to_ascii_lowercase();
    while s.ends_with('\\') && !(s.len() == 3 && s.as_bytes().get(1) == Some(&b':')) {
        s.pop();
    }
    s
}

/// 判断目标目录是否已被任意 Defender ExclusionPath 精确命中或父级目录覆盖
pub(crate) fn is_path_covered_by_exclusions(target: &str, exclusions: &[String]) -> bool {
    let target_norm = normalize_win_path(target);
    if target_norm.is_empty() {
        return false;
    }
    exclusions.iter().any(|raw| {
        let excl = normalize_win_path(raw);
        if excl.is_empty() {
            return false;
        }
        if excl == target_norm {
            return true;
        }
        if excl.ends_with('\\') {
            target_norm.starts_with(&excl)
        } else {
            target_norm.starts_with(&format!("{excl}\\"))
        }
    })
}

#[cfg(windows)]
fn encode_ps_utf16_base64(script: &str) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(windows)]
fn run_ps_with_timeout(script: &str, timeout: Duration) -> Result<std::process::Output, String> {
    let encoded = encode_ps_utf16_base64(script);
    let mut std_cmd = new_hidden_command("powershell").into_std();
    std_cmd
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = std_cmd.spawn().map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().map_err(|e| e.to_string()),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("PowerShell 执行超时".to_string());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// 内部统一查询：返回 (DefenderExclusionStatus, current_process_is_admin)
fn query_defender_state(data_root: &Path) -> (DefenderExclusionStatus, bool) {
    let target_dir = data_root.to_string_lossy().to_string();

    #[cfg(not(windows))]
    {
        return (
            DefenderExclusionStatus {
                supported: false,
                realtime_enabled: false,
                excluded: false,
                target_dir,
                detail: "非 Windows 平台无需配置 Defender 排除".to_string(),
            },
            false,
        );
    }

    #[cfg(windows)]
    {
        let script = "$OutputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); \
                      $p = Get-MpPreference -ErrorAction Stop; \
                      $paths = @($p.ExclusionPath | Where-Object { $_ -ne $null } | ForEach-Object { [string]$_ }); \
                      $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator); \
                      [PSCustomObject]@{ disabled = [bool]$p.DisableRealtimeMonitoring; paths = $paths; is_admin = $isAdmin } | ConvertTo-Json -Compress";

        let Ok(out) = run_ps_with_timeout(script, Duration::from_secs(5)) else {
            return (
                DefenderExclusionStatus {
                    supported: false,
                    realtime_enabled: false,
                    excluded: false,
                    target_dir,
                    detail: "当前系统未启用标准 Windows Defender 服务，已跳过检测".to_string(),
                },
                false,
            );
        };

        if !out.status.success() {
            return (
                DefenderExclusionStatus {
                    supported: false,
                    realtime_enabled: false,
                    excluded: false,
                    target_dir,
                    detail: "无法读取 Windows Defender 首选项，可能由第三方安全软件接管".to_string(),
                },
                false,
            );
        }

        let raw_json = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let parsed: Result<MpPreferenceDto, _> = serde_json::from_str(&raw_json);
        let Ok(pref) = parsed else {
            return (
                DefenderExclusionStatus {
                    supported: false,
                    realtime_enabled: false,
                    excluded: false,
                    target_dir,
                    detail: "未能解析 Windows Defender 排除配置".to_string(),
                },
                false,
            );
        };

        let realtime_enabled = !pref.disabled;
        let excluded = is_path_covered_by_exclusions(&target_dir, &pref.paths);
        let detail = if excluded {
            format!("已将 {target_dir} 加入 Windows Defender 排除目录，避免实时扫描拖慢 Gradle / Kotlin 编译")
        } else if !realtime_enabled {
            "Windows Defender 实时防护当前未开启".to_string()
        } else {
            format!("Windows Defender 实时防护正在扫描 {target_dir} 内的数千个 class/dex 文件，建议一键加入排除列表提速编译")
        };

        (
            DefenderExclusionStatus {
                supported: true,
                realtime_enabled,
                excluded,
                target_dir,
                detail,
            },
            pref.is_admin,
        )
    }
}

/// 只读检测数据根目录（workpace + gradle-home）是否已加入 Windows Defender 排除列表
pub fn check_data_root_exclusion(data_root: &Path) -> DefenderExclusionStatus {
    query_defender_state(data_root).0
}

#[cfg(windows)]
fn validate_exclusion_path(target_dir: &Path) -> AppResult<String> {
    let dir_str = target_dir.to_string_lossy().trim().to_string();
    if dir_str.is_empty()
        || dir_str.contains('\r')
        || dir_str.contains('\n')
        || dir_str.contains('\0')
    {
        return Err(AppError::invalid_input(
            "目标排除目录路径无效",
            Some("请先在常规设置中选择有效的数据目录。".to_string()),
        ));
    }
    ensure_dir(target_dir)?;
    Ok(dir_str)
}

/// 若当前进程已处于管理员权限，则静默自动将目标目录加入 Windows Defender 排除列表（无需弹窗）
pub fn try_auto_exclude_if_elevated(data_root: &Path) -> Option<DefenderExclusionStatus> {
    #[cfg(not(windows))]
    {
        let _ = data_root;
        None
    }

    #[cfg(windows)]
    {
        let (status, is_admin) = query_defender_state(data_root);
        if !(status.supported && status.realtime_enabled && !status.excluded && is_admin) {
            return None;
        }
        let dir_str = validate_exclusion_path(data_root).ok()?;
        let escaped = dir_str.replace('\'', "''");
        let script = format!("Add-MpPreference -ExclusionPath '{escaped}'");
        let out = run_ps_with_timeout(&script, Duration::from_secs(10)).ok()?;
        if !out.status.success() {
            return None;
        }
        let updated = check_data_root_exclusion(data_root);
        updated.excluded.then_some(updated)
    }
}

/// 请求将指定目录加入 Windows Defender 排除列表（管理员权限直接生效，普通权限弹系统 UAC 授权）
pub fn request_add_defender_exclusion(target_dir: &Path) -> AppResult<DefenderExclusionStatus> {
    #[cfg(not(windows))]
    {
        let _ = target_dir;
        return Err(AppError::coded(
            "DEFENDER_UNSUPPORTED",
            "当前操作系统不支持 Windows Defender 排除配置",
            None,
            None,
        ));
    }

    #[cfg(windows)]
    {
        let dir_str = validate_exclusion_path(target_dir)?;
        let (current, is_admin) = query_defender_state(target_dir);
        if current.supported && current.excluded {
            return Ok(current);
        }

        let escaped = dir_str.replace('\'', "''");
        let inner_script = format!("Add-MpPreference -ExclusionPath '{escaped}'");

        if is_admin {
            let out = run_ps_with_timeout(&inner_script, Duration::from_secs(15)).map_err(|e| {
                AppError::coded(
                    "DEFENDER_ADD_FAILED",
                    format!("添加 Windows Defender 排除目录失败: {e}"),
                    Some("请检查是否被系统组策略限制，或前往 Windows 安全中心手动添加。".to_string()),
                    None,
                )
            })?;
            if !out.status.success() {
                let err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(AppError::coded(
                    "DEFENDER_ADD_FAILED",
                    "添加 Windows Defender 排除目录失败",
                    Some("请检查是否被系统组策略限制，或前往 Windows 安全中心手动添加。".to_string()),
                    (!err_msg.is_empty()).then_some(err_msg),
                ));
            }
        } else {
            let inner_b64 = encode_ps_utf16_base64(&inner_script);
            let launch_script = format!(
                "Start-Process powershell -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{inner_b64}'"
            );

            let out = run_ps_with_timeout(&launch_script, Duration::from_secs(45)).map_err(|e| {
                AppError::coded(
                    "DEFENDER_ELEVATION_FAILED",
                    format!("拉起管理员授权窗口失败: {e}"),
                    Some("请在弹出的 UAC 授权窗口点击「是」，或手动在 Windows 安全中心添加排除文件夹。".to_string()),
                    None,
                )
            })?;

            if !out.status.success() {
                let err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(AppError::coded(
                    "DEFENDER_ELEVATION_CANCELLED",
                    "未完成管理员授权或添加排除目录失败",
                    Some("如需编译提速，请在弹出的 UAC 窗口选择「是」完成授权。".to_string()),
                    (!err_msg.is_empty()).then_some(err_msg),
                ));
            }
        }

        let updated = check_data_root_exclusion(target_dir);
        if updated.supported && !updated.excluded {
            return Err(AppError::coded(
                "DEFENDER_EXCLUSION_NOT_APPLIED",
                "已授权但未在 Defender 排除列表中检测到该目录",
                Some("请检查是否被系统组策略限制，或前往「Windows 安全中心 -> 病毒和威胁防护 -> 排除项」手动添加。".to_string()),
                None,
            ));
        }

        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_path_covered_by_exclusions_handles_exact_parent_and_boundary() {
        let exclusions = vec![
            r"D:\AndroidBundlerData".to_string(),
            r"C:\Cache\".to_string(),
        ];
        assert!(is_path_covered_by_exclusions(
            "d:/androidbundlerdata",
            &exclusions
        ));
        assert!(is_path_covered_by_exclusions(
            r"D:\AndroidBundlerData\workspaces\proj-1",
            &exclusions
        ));
        assert!(is_path_covered_by_exclusions(
            r"C:\Cache\sub",
            &exclusions
        ));
        // 必须严守目录边界，避免把 D:\AndroidBundlerData2 误判为已排除
        assert!(!is_path_covered_by_exclusions(
            r"D:\AndroidBundlerData2",
            &exclusions
        ));
        assert!(!is_path_covered_by_exclusions(
            r"E:\OtherDir",
            &exclusions
        ));
    }

    #[cfg(windows)]
    #[test]
    fn test_encode_ps_utf16_base64() {
        // "abc" UTF-16LE = [0x61, 0x00, 0x62, 0x00, 0x63, 0x00] -> "YQBiAGMA"
        assert_eq!(encode_ps_utf16_base64("abc"), "YQBiAGMA");
    }
}
