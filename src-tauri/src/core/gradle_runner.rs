use crate::error::{AppError, AppResult};
use crate::models::build::BuildDiagnosis;
use crate::models::signing::SigningSecret;
use crate::utils::process::{new_hidden_command, run_streaming_command};
use crate::utils::redact::redact_line;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// 判断 Gradle 错误日志是否由输出目录/文件被进程锁定引起
pub fn is_gradle_dir_lock_log(recent_lines: &[String]) -> bool {
    let lower = recent_lines.join("\n").to_lowercase();
    lower.contains("unable to delete directory")
        || lower.contains("unable to delete file")
        || lower.contains("failed to delete some children")
        || lower.contains("being used by another process")
        || lower.contains("另一个程序正在使用此文件")
}

/// 根据 Gradle 错误日志匹配中文智能诊断建议
pub fn diagnose_gradle_error(recent_lines: &[String]) -> BuildDiagnosis {
    let joined = recent_lines.join("\n");
    let lower = joined.to_lowercase();

    if is_gradle_dir_lock_log(recent_lines) {
        return BuildDiagnosis {
            title: "Gradle 输出目录被旧守护进程或外部程序锁定".to_string(),
            reason: "旧版 Gradle / Kotlin 守护进程（例如切换 JDK 后残留的后台进程）仍持有 app/build 下的文件句柄，导致当前构建无法清理输出目录。".to_string(),
            suggestion: "可点击下方「清理 Gradle 缓存」（会自动停止残留守护进程）后重新打包；若仍提示占用，请检查是否打开了工作区目录。".to_string(),
        };
    }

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

    if lower.contains("duplicate class") || lower.contains("checkreleaseduplicateclasses") {
        return BuildDiagnosis {
            title: "Android 依赖存在重复类冲突（Duplicate Class）".to_string(),
            reason: "不同 AAR / Maven 依赖（或旧版 android.support 与 AndroidX 库）引入了同名类。".to_string(),
            suggestion: "请查看下方终端日志中提示冲突的模块名，检查自研 AAR 或 UTS 插件依赖是否与内置库重复。".to_string(),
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

/// 解析 Gradle `> Task :...` 里程碑，将 Stage 4 的进度从 70% 平滑推进至 94%
fn match_gradle_task_progress(line: &str) -> Option<(u8, &'static str)> {
    let trimmed = line.trim();
    if !trimmed.starts_with("> Task ") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("prebuild") || lower.contains("check") && lower.contains("aar") {
        Some((72, "Gradle 校验依赖与构建图"))
    } else if lower.contains("process") && lower.contains("manifest") {
        Some((75, "Gradle 合并 AndroidManifest"))
    } else if lower.contains("mergeresources") || lower.contains("process") && lower.contains("resources") {
        Some((78, "Gradle 编译与合并资源"))
    } else if lower.contains("compile") && (lower.contains("kotlin") || lower.contains("java")) {
        Some((82, "Gradle 编译 Kotlin / Java 源码"))
    } else if lower.contains("merge") && lower.contains("assets") {
        Some((85, "Gradle 合并前端 Assets 资源"))
    } else if lower.contains("dex") || lower.contains("minify") || lower.contains("r8") {
        Some((88, "Gradle 生成与合并 DEX 字节码"))
    } else if lower.contains("merge") && lower.contains("jnilibs") {
        Some((90, "Gradle 打包原生 SO 动态库"))
    } else if lower.contains("package") {
        Some((92, "Gradle 封装并签名 APK"))
    } else if lower.contains("assemble") {
        Some((94, "Gradle 编译签名收尾"))
    } else {
        None
    }
}

/// 异步执行 gradlew.bat 并流式推送日志与实时任务进度，支持取消时清理 Windows 进程树
pub async fn run_gradle_build<F, P>(
    workspace_dir: &Path,
    task_name: &str,
    runtime_envs: &HashMap<String, String>,
    signing_secret: Option<&SigningSecret>,
    redact_enabled: bool,
    cancel_token: CancellationToken,
    child_pid_slot: Arc<Mutex<Option<u32>>>,
    mut on_log: F,
    mut on_progress: P,
) -> AppResult<()>
where
    F: FnMut(&str, String) + Send,
    P: FnMut(u8, &str) + Send,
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
    cmd.args(&args).current_dir(workspace_dir).envs(&envs);

    let mut recent_errors: VecDeque<String> = VecDeque::with_capacity(205);
    let mut max_progress: u8 = 70;

    let status = run_streaming_command(
        cmd,
        None,
        Some(&cancel_token),
        Some(&child_pid_slot),
        |is_err, line| {
            let clean = if redact_enabled {
                redact_line(&line, &secrets_to_mask)
            } else {
                line
            };
            if is_err {
                if recent_errors.len() >= 200 {
                    recent_errors.pop_front();
                }
                recent_errors.push_back(clean.clone());
                on_log("error", clean);
            } else {
                if let Some((pct, label)) = match_gradle_task_progress(&clean) {
                    if pct > max_progress {
                        max_progress = pct;
                        on_progress(pct, label);
                    }
                }
                on_log("info", clean);
            }
        },
    )
    .await?;

    if !status.success() {
        let recent_vec: Vec<String> = recent_errors.into_iter().collect();
        let diag = diagnose_gradle_error(&recent_vec);
        let err_code = if is_gradle_dir_lock_log(&recent_vec) {
            "GRADLE_DIR_LOCKED"
        } else {
            "GRADLE_BUILD_FAILED"
        };
        return Err(AppError::coded(
            err_code,
            format!("Gradle 编译失败（退出码 {:?}）: {}", status.code(), diag.title),
            Some(diag.suggestion),
            Some(diag.reason),
        ));
    }

    Ok(())
}

/// 异步预热匹配工作区 JVM 配置的 Gradle Daemon（在 Stage 1 前端编译期间并发跑 `gradlew help` 掩盖冷启耗时）
pub async fn warmup_gradle_daemon(
    workspace_dir: &Path,
    runtime_envs: &HashMap<String, String>,
    cancel_token: CancellationToken,
) -> bool {
    let gradlew = workspace_dir.join("gradlew.bat");
    let wrapper_jar = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.jar");
    if !gradlew.exists() || !wrapper_jar.exists() {
        return false;
    }

    let mut cmd = new_hidden_command("cmd.exe");
    cmd.args([
        "/C",
        "gradlew.bat",
        "help",
        "--console=plain",
        "-Dfile.encoding=UTF-8",
    ])
    .current_dir(workspace_dir)
    .envs(runtime_envs);

    let local_pid = Arc::new(Mutex::new(None));
    match run_streaming_command(cmd, None, Some(&cancel_token), Some(&local_pid), |_, _| {}).await
    {
        Ok(status) => status.success(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_gradle_dir_lock_log_and_diagnosis() {
        let lines = vec![
            "> Task :app:mergeDexRelease FAILED".to_string(),
            "Execution failed for task ':app:mergeDexRelease'.".to_string(),
            "> Unable to delete directory 'D:\\AndroidBundlerData\\workspaces\\proj-1\\app\\build\\intermediates\\dex\\release\\mergeDexRelease'".to_string(),
            "    Failed to delete some children. This might happen because a process has files open or has its working directory set in the target directory.".to_string(),
        ];
        assert!(is_gradle_dir_lock_log(&lines));
        let diag = diagnose_gradle_error(&lines);
        assert!(diag.title.contains("锁定"));
        assert!(diag.suggestion.contains("清理 Gradle 缓存"));

        let unrelated = vec!["Execution failed for task ':app:compileReleaseKotlin'.".to_string()];
        assert!(!is_gradle_dir_lock_log(&unrelated));
    }
}
