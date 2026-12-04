use crate::error::{AppError, AppResult};
use crate::models::settings::GlobalSettings;
use crate::models::signing::{GenerateKeystoreRequest, KeystoreInspectResult, SigningSecret};
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use regex::Regex;
use std::path::{Path, PathBuf};

const KEYRING_SERVICE: &str = "com.thgoing.apk-builder.signing";
const LEGACY_KEYRING_SERVICE: &str = "com.internal.android-bundle.signing";

/// 保存项目签名密码至 Windows Credential Manager
pub fn save_signing_secret(project_id: &str, secret: &SigningSecret) -> AppResult<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, project_id).map_err(|e| {
        AppError::coded("KEYRING_ERROR", format!("无法访问系统凭据库: {e}"), None, None)
    })?;
    let json = serde_json::to_string(secret)?;
    entry.set_password(&json).map_err(|e| {
        AppError::coded("KEYRING_SAVE_ERROR", format!("保存签名密码失败: {e}"), None, None)
    })?;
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
            Ok(Some(parsed))
        }
        Err(keyring::Error::NoEntry) => {
            if let Ok(legacy) = keyring::Entry::new(LEGACY_KEYRING_SERVICE, project_id) {
                if let Ok(raw) = legacy.get_password() {
                    let parsed: SigningSecret = serde_json::from_str(&raw)?;
                    let _ = entry.set_password(&raw);
                    return Ok(Some(parsed));
                }
            }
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

    if let Some(jh) = envs.get("JAVA_HOME") {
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

/// 调用 keytool 一键生成 .jks 签名证书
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
    let dname = format!("CN={}, OU=Dev, O=Corp, L=CN, ST=CN, C=CN", req.common_name);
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
        "-storepass",
        &req.store_password,
        "-keypass",
        key_pass,
        "-dname",
        &dname,
    ]);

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

/// 读取 Keystore 证书指纹信息（SHA1 / MD5 / SHA256 / 有效期 / Alias）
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

    let saved_secret = project_id
        .and_then(|pid| load_signing_secret(pid).ok().flatten());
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
        "-storepass",
        &store_pass,
        "-J-Duser.language=en",
    ]);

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

    let re_alias = Regex::new(r"(?im)^Alias name:\s*(.+)$").unwrap();
    let aliases: Vec<String> = re_alias
        .captures_iter(&stdout)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .collect();

    let active_alias = if !preferred_alias.is_empty() && aliases.iter().any(|a| a == preferred_alias)
    {
        preferred_alias.to_string()
    } else {
        aliases
            .first()
            .cloned()
            .unwrap_or_else(|| preferred_alias.to_string())
    };

    let re_sha1 = Regex::new(r"(?im)SHA1:\s*([0-9A-F:]+)").unwrap();
    let re_md5 = Regex::new(r"(?im)MD5:\s*([0-9A-F:]+)").unwrap();
    let re_sha256 = Regex::new(r"(?im)SHA256:\s*([0-9A-F:]+)").unwrap();
    let re_until = Regex::new(r"(?im)until:\s*(.+)$").unwrap();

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
        exp_cmd.args([
            "-exportcert",
            "-keystore",
            keystore_path,
            "-alias",
            &active_alias,
            "-storepass",
            &store_pass,
        ]);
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
    let re = Regex::new(r"^[A-Za-z]{3}\s+([A-Za-z]{3})\s+(\d{1,2})\s+\d{2}:\d{2}:\d{2}\s+\S+\s+(\d{4})$")
        .unwrap();
    if let Some(cap) = re.captures(raw.trim()) {
        let month = match &cap[1] {
            "Jan" => "01",
            "Feb" => "02",
            "Mar" => "03",
            "Apr" => "04",
            "May" => "05",
            "Jun" => "06",
            "Jul" => "07",
            "Aug" => "08",
            "Sep" => "09",
            "Oct" => "10",
            "Nov" => "11",
            "Dec" => "12",
            _ => return raw.to_string(),
        };
        let day = format!("{:02}", cap[2].parse::<u32>().unwrap_or(1));
        return format!("{}-{}-{}", &cap[3], month, day);
    }
    raw.to_string()
}
