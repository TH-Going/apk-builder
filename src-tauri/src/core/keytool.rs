use crate::error::{AppError, AppResult};
use crate::models::settings::GlobalSettings;
use crate::models::signing::{GenerateKeystoreRequest, KeystoreInspectResult, SigningSecret};
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const KEYRING_SERVICE: &str = "com.thgoing.apk-builder.signing";
const LEGACY_KEYRING_SERVICE: &str = "com.internal.android-bundle.signing";

/// 进程内缓存 `project_id -> 是否已保存凭据`，避免列表查询时对每个项目重复发起 Win32 Credential Manager IPC
fn has_secret_cache() -> &'static Mutex<HashMap<String, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 清除单个项目的凭据存在缓存（如删除项目时调用）
pub fn invalidate_secret_cache(project_id: &str) {
    has_secret_cache().lock().unwrap().remove(project_id);
}

/// 保存项目签名密码至 Windows Credential Manager
pub fn save_signing_secret(project_id: &str, secret: &SigningSecret) -> AppResult<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, project_id).map_err(|e| {
        AppError::coded("KEYRING_ERROR", format!("无法访问系统凭据库: {e}"), None, None)
    })?;
    let json = serde_json::to_string(secret)?;
    entry.set_password(&json).map_err(|e| {
        AppError::coded("KEYRING_SAVE_ERROR", format!("保存签名密码失败: {e}"), None, None)
    })?;
    has_secret_cache()
        .lock()
        .unwrap()
        .insert(project_id.to_string(), true);
    Ok(())
}

/// 读取项目签名密码（仅后端内部构建/验签使用，绝不对外传输；兼容旧品牌凭据自动迁移）
pub fn load_signing_secret(project_id: &str) -> AppResult<Option<SigningSecret>> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, project_id).map_err(|e| {
        AppError::coded("KEYRING_ERROR", format!("无法访问系统凭据库: {e}"), None, None)
    })?;
    match entry.get_password() {
        Ok(raw) => {
            let parsed: SigningSecret = serde_json::from_str(&raw)?;
            has_secret_cache()
                .lock()
                .unwrap()
                .insert(project_id.to_string(), true);
            Ok(Some(parsed))
        }
        Err(keyring::Error::NoEntry) => {
            if let Ok(legacy) = keyring::Entry::new(LEGACY_KEYRING_SERVICE, project_id) {
                if let Ok(raw) = legacy.get_password() {
                    let parsed: SigningSecret = serde_json::from_str(&raw)?;
                    let _ = entry.set_password(&raw);
                    has_secret_cache()
                        .lock()
                        .unwrap()
                        .insert(project_id.to_string(), true);
                    return Ok(Some(parsed));
                }
            }
            has_secret_cache()
                .lock()
                .unwrap()
                .insert(project_id.to_string(), false);
            Ok(None)
        }
        Err(e) => Err(AppError::coded(
            "KEYRING_LOAD_ERROR",
            format!("读取签名密码失败: {e}"),
            None,
            None,
        )),
    }
}

pub fn has_signing_secret(project_id: &str) -> bool {
    if let Some(cached) = has_secret_cache().lock().unwrap().get(project_id).copied() {
        return cached;
    }
    load_signing_secret(project_id)
        .ok()
        .flatten()
        .is_some()
}

/// 定位可用的 keytool.exe（优先复用 mise 提供的 JAVA_HOME）
pub async fn resolve_keytool_binary(settings: &GlobalSettings) -> AppResult<PathBuf> {
    let envs = crate::core::mise::resolve_runtime_envs(
        settings,
        &settings.mise_root_dir(),
        "temurin-17",
        None,
        None,
    )
    .await
    .unwrap_or_default();

    if let Some((_, jh)) = envs.iter().find(|(k, _)| k.eq_ignore_ascii_case("JAVA_HOME")) {
        let candidate = PathBuf::from(jh).join("bin").join("keytool.exe");
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_var) {
            let c = p.join("keytool.exe");
            if c.exists() {
                return Ok(c);
            }
        }
    }

    Err(AppError::coded(
        "KEYTOOL_NOT_FOUND",
        "未找到 keytool.exe（需要 JDK）",
        Some("请先在「环境与 SDK」页安装 JDK 17，或在设置中配置本机 JAVA_HOME。".to_string()),
        None,
    ))
}

/// 按 RFC 2253 转义 Distinguished Name 字段中的特殊字符（防止含逗号/引号导致 keytool 解析失败）
fn escape_dname_value(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.trim().chars() {
        match ch {
            ',' | '+' | '"' | '\\' | '<' | '>' | ';' | '=' => {
                out.push('\\');
                out.push(ch);
            }
            '\r' | '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    if out.is_empty() {
        "Internal Corp".to_string()
    } else {
        out
    }
}

/// 调用 keytool 一键生成 .jks 签名证书（通过 `-storepass:env` / `-keypass:env` 传递口令，命令行零明文暴露）
pub async fn generate_keystore(
    settings: &GlobalSettings,
    req: &GenerateKeystoreRequest,
) -> AppResult<KeystoreInspectResult> {
    if req.store_password.len() < 6 {
        return Err(AppError::invalid_input(
            "证书密码长度不能少于 6 位",
            None,
        ));
    }

    let keytool = resolve_keytool_binary(settings).await?;
    let target = Path::new(&req.keystore_path);
    if let Some(parent) = target.parent() {
        ensure_dir(parent)?;
    }

    let validity_days = req.validity_years.max(1) * 365;
    let safe_cn = escape_dname_value(&req.common_name);
    let dname = format!("CN={safe_cn}, OU=Dev, O=Corp, L=CN, ST=CN, C=CN");
    let key_pass = if req.key_password.is_empty() {
        &req.store_password
    } else {
        &req.key_password
    };

    let mut cmd = new_hidden_command(&keytool.to_string_lossy());
    cmd.args([
        "-genkeypair",
        "-v",
        "-keystore",
        &req.keystore_path,
        "-alias",
        &req.key_alias,
        "-keyalg",
        "RSA",
        "-keysize",
        "2048",
        "-validity",
        &validity_days.to_string(),
        "-storepass:env",
        "KEYTOOL_STORE_PASS",
        "-keypass:env",
        "KEYTOOL_KEY_PASS",
        "-dname",
        &dname,
    ])
    .env("KEYTOOL_STORE_PASS", &req.store_password)
    .env("KEYTOOL_KEY_PASS", key_pass);

    let out = cmd.output().await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(AppError::coded(
            "KEYTOOL_GEN_FAILED",
            "生成 Keystore 证书失败",
            Some("请检查目标路径是否已存在同名证书文件。".to_string()),
            Some(stderr),
        ));
    }

    // 同步加密保存密码至系统凭据库
    save_signing_secret(
        &req.project_id,
        &SigningSecret {
            store_password: req.store_password.clone(),
            key_password: key_pass.to_string(),
        },
    )?;

    inspect_keystore(
        settings,
        &req.keystore_path,
        &req.key_alias,
        Some(&req.store_password),
        Some(&req.project_id),
    )
    .await
}

/// 读取 Keystore 证书指纹信息（SHA1 / MD5 / SHA256 / 有效期 / Alias），命令行零明文密码
pub async fn inspect_keystore(
    settings: &GlobalSettings,
    keystore_path: &str,
    preferred_alias: &str,
    explicit_store_pass: Option<&str>,
    project_id: Option<&str>,
) -> AppResult<KeystoreInspectResult> {
    if keystore_path.trim().is_empty() || !Path::new(keystore_path).exists() {
        return Err(AppError::not_found(format!(
            "证书文件不存在: {keystore_path}"
        )));
    }

    let saved_secret = project_id.and_then(|pid| load_signing_secret(pid).ok().flatten());
    let has_saved = saved_secret.is_some();

    let store_pass = explicit_store_pass
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| saved_secret.map(|s| s.store_password))
        .ok_or_else(|| {
            AppError::coded(
                "SIGNING_PASSWORD_REQUIRED",
                "尚未保存该项目的证书密码，无法读取指纹",
                Some("请在桌面端「打包配置 → 签名证书」中输入并安全保存 Store Password。".to_string()),
                None,
            )
        })?;

    let keytool = resolve_keytool_binary(settings).await?;
    let mut cmd = new_hidden_command(&keytool.to_string_lossy());
    cmd.args([
        "-list",
        "-v",
        "-keystore",
        keystore_path,
        "-storepass:env",
        "KEYTOOL_STORE_PASS",
        "-J-Duser.language=en",
    ])
    .env("KEYTOOL_STORE_PASS", &store_pass);

    let out = cmd.output().await?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        return Err(AppError::coded(
            "KEYTOOL_INSPECT_FAILED",
            "读取证书失败（可能是密码错误或证书格式损坏）",
            Some("请核对 Store Password 是否正确。".to_string()),
            Some(if stderr.is_empty() { stdout } else { stderr }),
        ));
    }

    static RE_ALIAS: OnceLock<Regex> = OnceLock::new();
    static RE_SHA1: OnceLock<Regex> = OnceLock::new();
    static RE_MD5: OnceLock<Regex> = OnceLock::new();
    static RE_SHA256: OnceLock<Regex> = OnceLock::new();
    static RE_UNTIL: OnceLock<Regex> = OnceLock::new();

    let re_alias = RE_ALIAS.get_or_init(|| Regex::new(r"(?im)^Alias name:\s*(.+)$").unwrap());
    let aliases: Vec<String> = re_alias
        .captures_iter(&stdout)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .collect();

    let active_alias =
        if !preferred_alias.is_empty() && aliases.iter().any(|a| a == preferred_alias) {
            preferred_alias.to_string()
        } else {
            aliases
                .first()
                .cloned()
                .unwrap_or_else(|| preferred_alias.to_string())
        };

    let re_sha1 = RE_SHA1.get_or_init(|| Regex::new(r"(?im)SHA1:\s*([0-9A-F:]+)").unwrap());
    let re_md5 = RE_MD5.get_or_init(|| Regex::new(r"(?im)MD5:\s*([0-9A-F:]+)").unwrap());
    let re_sha256 = RE_SHA256.get_or_init(|| Regex::new(r"(?im)SHA256:\s*([0-9A-F:]+)").unwrap());
    let re_until = RE_UNTIL.get_or_init(|| Regex::new(r"(?im)until:\s*(.+)$").unwrap());

    let sha1 = re_sha1
        .captures(&stdout)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    let mut md5 = re_md5
        .captures(&stdout)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();

    // JDK 17+ 的 keytool -list 默认省略 MD5，通过 -exportcert 导出 DER 字节在 Rust 侧精确计算真实 MD5
    if md5.is_empty() && !active_alias.is_empty() {
        let mut exp_cmd = new_hidden_command(&keytool.to_string_lossy());
        exp_cmd
            .args([
                "-exportcert",
                "-keystore",
                keystore_path,
                "-alias",
                &active_alias,
                "-storepass:env",
                "KEYTOOL_STORE_PASS",
            ])
            .env("KEYTOOL_STORE_PASS", &store_pass);
        if let Ok(exp_out) = exp_cmd.output().await {
            if exp_out.status.success() && !exp_out.stdout.is_empty() {
                let digest = md5::compute(&exp_out.stdout);
                md5 = digest
                    .0
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(":");
            }
        }
    }

    let sha256 = re_sha256
        .captures(&stdout)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    let raw_until = re_until
        .captures(&stdout)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_else(|| "未知".to_string());
    let valid_until = format_keytool_date(&raw_until);

    Ok(KeystoreInspectResult {
        keystore_path: keystore_path.to_string(),
        key_alias: active_alias,
        aliases,
        sha1,
        md5,
        sha256,
        valid_until,
        has_saved_secret: has_saved,
    })
}

/// 将 keytool 英文日期（如 "Sat Apr 28 16:24:13 GMT+08:00 2125"）美化为 "2125-04-28"
fn format_keytool_date(raw: &str) -> String {
    static RE_DATE: OnceLock<Regex> = OnceLock::new();
    static RE_YMD_PREFIX: OnceLock<Regex> = OnceLock::new();
    let trimmed = raw.trim();
    let re_ymd = RE_YMD_PREFIX.get_or_init(|| Regex::new(r"^(\d{4}-\d{2}-\d{2})\b").unwrap());
    if let Some(cap) = re_ymd.captures(trimmed) {
        return cap[1].to_string();
    }
    let re = RE_DATE.get_or_init(|| {
        Regex::new(r"^[A-Za-z]{3}\s+([A-Za-z]{3})\s+(\d{1,2})\s+\d{2}:\d{2}:\d{2}\s+.+?\s+(\d{4})$")
            .unwrap()
    });
    if let Some(cap) = re.captures(trimmed) {
        let month = match cap[1].to_ascii_lowercase().as_str() {
            "jan" => "01",
            "feb" => "02",
            "mar" => "03",
            "apr" => "04",
            "may" => "05",
            "jun" => "06",
            "jul" => "07",
            "aug" => "08",
            "sep" => "09",
            "oct" => "10",
            "nov" => "11",
            "dec" => "12",
            _ => return raw.to_string(),
        };
        let day = format!("{:02}", cap[2].parse::<u32>().unwrap_or(1));
        return format!("{}-{}-{}", &cap[3], month, day);
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::format_keytool_date;

    #[test]
    fn test_format_keytool_date_formats_to_yyyy_mm_dd() {
        assert_eq!(
            format_keytool_date("Sat Apr 28 16:24:13 GMT+08:00 2125"),
            "2125-04-28"
        );
        assert_eq!(
            format_keytool_date("Mon Nov 9 09:05:03 CST 2126"),
            "2126-11-09"
        );
        assert_eq!(
            format_keytool_date("Fri Jan 01 00:00:00 China Standard Time 2050"),
            "2050-01-01"
        );
        assert_eq!(
            format_keytool_date("2125-04-28 16:24:13"),
            "2125-04-28"
        );
        assert_eq!(format_keytool_date("2125-04-28"), "2125-04-28");
    }
}
