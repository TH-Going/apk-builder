use crate::error::{AppError, AppResult};
use crate::models::build::BuildDiagnosis;
use crate::models::signing::SigningSecret;
use crate::utils::process::{kill_process_tree, new_hidden_command};
use crate::utils::redact::redact_line;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

/// 根据 Gradle 错误日志匹配中文智能诊断建议
pub fn diagnose_gradle_error(recent_lines: &[String]) -> BuildDiagnosis {
    let joined = recent_lines.join("\n");
    let lower = joined.to_lowercase();

    if lower.contains("unsupported class file major version")
        || lower.contains("class file version 65.0")
        || lower.contains("requires java 17")
        || lower.contains("requires java 21")
        || lower.contains("android gradle plugin requires java")
    {
        return BuildDiagnosis {
            title: "JDK 版本与 Android Gradle 插件不兼容".to_string(),
            reason: "uni-app / VDOM (AGP 8.x) 需要 JDK 17，uni-app x 蒸汽模式 (AGP 9.x / Gradle 9.x) 需要 JDK 21。".to_string(),
            suggestion: "请打开「系统设置 → 环境与 SDK」确认已安装 java@temurin-17 与 java@temurin-21 后重试。".to_string(),
        };
    }

    if lower.contains("could not resolve")
        || lower.contains("read timed out")
        || lower.contains("unknownhostexception")
        || lower.contains("connect timed out")
    {
        return BuildDiagnosis {
            title: "Gradle 依赖下载超时或网络受阻".to_string(),
            reason: "Maven / Google / JitPack 仓库拉取依赖失败，常见于国内直连超时。".to_string(),
            suggestion: "请打开左下角「系统设置」确认已开启镜像加速，若含 JitPack/Google 依赖请配置 HTTP 代理后重试。".to_string(),
        };
    }

    if lower.contains("expiredtargetsdkversion") || lower.contains("lintvitalrelease") {
        return BuildDiagnosis {
            title: "Android Lint Release 校验未通过（如 targetSdk 低于 Google Play 要求）".to_string(),
            reason: "当前项目 targetSdk 低于 33，触发了 AGP 默认的 Google Play 合规检查。".to_string(),
            suggestion: "内部应用请在「项目配置 → 高级编译参数」取消勾选「上架 Google Play」，或将 targetSdk 提升至 33 及以上后重试。".to_string(),
        };
    }

    if lower.contains("manifest merger failed") {
        return BuildDiagnosis {
            title: "AndroidManifest.xml 节点合并冲突".to_string(),
            reason: "不同三方 SDK 或自研 .aar 插件在 Manifest 中声明了冲突的节点或 placeholder。".to_string(),
            suggestion: "请查看下方终端日志中提示冲突的属性名，核对「项目配置 → 三方模块与原生插件」中的配方参数是否填写完整。".to_string(),
        };
    }

    if lower.contains("keystore was tampered with")
        || lower.contains("password was incorrect")
        || lower.contains("failed to read key")
    {
        return BuildDiagnosis {
            title: "签名证书密码或 Alias 校验失败".to_string(),
            reason: "Gradle 使用的 Store Password / Key Password 或 Alias 与 .jks 文件不匹配。".to_string(),
            suggestion: "请前往「项目配置 → 签名证书」重新输入密码并点击「保存凭据」。".to_string(),
        };
    }

    BuildDiagnosis {
        title: "Gradle 编译失败".to_string(),
        reason: "构建进程返回非零退出码，请查看下方终端日志中的详细报错。".to_string(),
        suggestion: "若怀疑缓存损坏，可点击下方「清理 Gradle 缓存」（或在右上角「…」菜单中清理）后重新构建。".to_string(),
    }
}

/// 异步执行 gradlew.bat 并流式推送日志，支持取消时清理 Windows 进程树
pub async fn run_gradle_build<F>(
    workspace_dir: &Path,
    task_name: &str,
    runtime_envs: &HashMap<String, String>,
    signing_secret: Option<&SigningSecret>,
    redact_enabled: bool,
    cancel_token: CancellationToken,
    child_pid_slot: Arc<Mutex<Option<u32>>>,
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(&str, String) + Send,
{
    let gradlew = workspace_dir.join("gradlew.bat");
    if !gradlew.exists() {
        return Err(AppError::coded(
            "GRADLEW_NOT_FOUND",
            format!("工作区缺少 gradlew.bat: {}", gradlew.display()),
            Some("请确认已登记包含 HBuilder-Integrate-AS 的完整 DCloud Android 离线 SDK。".to_string()),
            None,
        ));
    }

    let mut envs = runtime_envs.clone();
    let mut secrets_to_mask = Vec::new();
    if let Some(sec) = signing_secret {
        envs.insert(
            "ORG_GRADLE_PROJECT_SIGN_STORE_PASS".to_string(),
            sec.store_password.clone(),
        );
        envs.insert(
            "ORG_GRADLE_PROJECT_SIGN_KEY_PASS".to_string(),
            sec.key_password.clone(),
        );
        secrets_to_mask.push(sec.store_password.clone());
        secrets_to_mask.push(sec.key_password.clone());
    }

    let args = vec![
        "/C".to_string(),
        "gradlew.bat".to_string(),
        task_name.to_string(),
        "--console=plain".to_string(),
        "-Dfile.encoding=UTF-8".to_string(),
    ];
    on_log(
        "info",
        format!("> gradlew.bat {task_name} --console=plain -Dfile.encoding=UTF-8"),
    );

    let mut cmd = new_hidden_command("cmd.exe");
    cmd.args(&args)
        .current_dir(workspace_dir)
        .envs(&envs)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    let pid = child.id();
    *child_pid_slot.lock().unwrap() = pid;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let mut out_reader = stdout.map(BufReader::new);
    let mut err_reader = stderr.map(BufReader::new);
    let mut out_buf = Vec::new();
    let mut err_buf = Vec::new();
    let mut recent_errors: Vec<String> = Vec::new();

    let decode_line = |buf: &mut Vec<u8>| -> String {
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        let s = String::from_utf8_lossy(buf).into_owned();
        buf.clear();
        s
    };

    loop {
        tokio::select! {
            _ = cancel_token.cancelled() => {
                if let Some(p) = pid {
                    kill_process_tree(p).await;
                }
                *child_pid_slot.lock().unwrap() = None;
                return Err(AppError::coded("BUILD_CANCELLED", "构建已被用户中止", None, None));
            }
            res = async {
                match out_reader.as_mut() {
                    Some(r) => r.read_until(b'\n', &mut out_buf).await,
                    None => std::future::pending().await,
                }
            } => {
                match res {
                    Ok(n) if n > 0 => {
                        let line = decode_line(&mut out_buf);
                        let clean = if redact_enabled { redact_line(&line, &secrets_to_mask) } else { line };
                        on_log("info", clean);
                    }
                    _ => {
                        out_reader = None;
                        if err_reader.is_none() { break; }
                    }
                }
            }
            res = async {
                match err_reader.as_mut() {
                    Some(r) => r.read_until(b'\n', &mut err_buf).await,
                    None => std::future::pending().await,
                }
            } => {
                match res {
                    Ok(n) if n > 0 => {
                        let line = decode_line(&mut err_buf);
                        let clean = if redact_enabled { redact_line(&line, &secrets_to_mask) } else { line };
                        if recent_errors.len() > 200 {
                            recent_errors.remove(0);
                        }
                        recent_errors.push(clean.clone());
                        on_log("error", clean);
                    }
                    _ => {
                        err_reader = None;
                        if out_reader.is_none() { break; }
                    }
                }
            }
        }
    }

    let status = child.wait().await?;
    *child_pid_slot.lock().unwrap() = None;

    if !status.success() {
        let diag = diagnose_gradle_error(&recent_errors);
        return Err(AppError::coded(
            "GRADLE_BUILD_FAILED",
            format!("Gradle 编译失败（退出码 {:?}）: {}", status.code(), diag.title),
            Some(diag.suggestion),
            Some(diag.reason),
        ));
    }

    Ok(())
}
