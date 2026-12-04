use crate::error::{AppError, AppResult};
use crate::models::env::AndroidComponentStatus;
use crate::models::settings::GlobalSettings;
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use futures_util::StreamExt;
use std::io::Write;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const CMDLINE_TOOLS_WIN_URL: &str =
    "https://dl.google.com/android/repository/commandlinetools-win-13114758_latest.zip";

/// 查找 Android SDK 中的 sdkmanager.bat
pub fn find_sdkmanager(android_sdk_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        android_sdk_dir
            .join("cmdline-tools")
            .join("latest")
            .join("bin")
            .join("sdkmanager.bat"),
        android_sdk_dir
            .join("tools")
            .join("bin")
            .join("sdkmanager.bat"),
    ];
    for c in candidates {
        if c.exists() {
            return Some(c);
        }
    }
    let cmdline_dir = android_sdk_dir.join("cmdline-tools");
    if let Ok(entries) = std::fs::read_dir(&cmdline_dir) {
        for entry in entries.flatten() {
            let p = entry.path().join("bin").join("sdkmanager.bat");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// 检测常用 Android SDK 组件是否齐备
pub fn inspect_android_components(android_sdk_dir: &Path) -> (bool, Vec<AndroidComponentStatus>) {
    let exists = android_sdk_dir.exists();
    let checks = vec![
        (
            "platforms;android-36",
            "Android 16 Platform (API 36 / 16KB 适配)",
            android_sdk_dir.join("platforms").join("android-36"),
        ),
        (
            "build-tools;36.0.0",
            "Build-Tools 36.0.0",
            android_sdk_dir.join("build-tools").join("36.0.0"),
        ),
        (
            "platforms;android-35",
            "Android 15 Platform (API 35)",
            android_sdk_dir.join("platforms").join("android-35"),
        ),
        (
            "platform-tools",
            "Android SDK Platform-Tools",
            android_sdk_dir.join("platform-tools"),
        ),
    ];

    let components = checks
        .into_iter()
        .map(|(id, label, path)| AndroidComponentStatus {
            id: id.to_string(),
            label: label.to_string(),
            status: if path.exists() {
                "installed".to_string()
            } else {
                "missing".to_string()
            },
        })
        .collect();

    (exists, components)
}

/// 免 Android Studio：自动下载官方轻量 commandlinetools-win 并解压至 <sdk_dir>/cmdline-tools/latest
pub async fn bootstrap_cmdline_tools<F>(
    settings: &GlobalSettings,
    target_sdk_dir: &Path,
    mut on_progress: F,
) -> AppResult<PathBuf>
where
    F: FnMut(u8, String) + Send,
{
    ensure_dir(target_sdk_dir)?;
    on_progress(2, "正在连接 Google 官方仓库下载轻量 Android Command-line Tools...".to_string());

    let mut builder = reqwest::Client::builder()
        .user_agent(concat!("apk-builder/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(20));

    if !settings.network.http_proxy.trim().is_empty() {
        if let Ok(proxy) = reqwest::Proxy::all(settings.network.http_proxy.trim()) {
            builder = builder.proxy(proxy);
        }
    }

    let client = builder.build().map_err(|e| {
        AppError::coded("HTTP_CLIENT_ERROR", format!("初始化下载客户端失败: {e}"), None, None)
    })?;

    let resp = client.get(CMDLINE_TOOLS_WIN_URL).send().await.map_err(|e| {
        AppError::coded(
            "CMDLINE_DOWNLOAD_FAILED",
            format!("下载 Android Command-line Tools 失败: {e}"),
            Some("请检查网络连接，或在「设置」中配置 HTTP 代理后重试。".to_string()),
            None,
        )
    })?;

    if !resp.status().is_success() {
        return Err(AppError::coded(
            "CMDLINE_DOWNLOAD_FAILED",
            format!("下载服务器返回异常状态码: {}", resp.status()),
            None,
            None,
        ));
    }

    let total_bytes = resp.content_length().unwrap_or(143_000_000);
    let tmp_zip = target_sdk_dir.join("cmdline-tools-download.zip.tmp");
    let mut file = std::fs::File::create(&tmp_zip)?;

    let mut downloaded: u64 = 0;
    let mut last_pct: u8 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| {
            AppError::coded("CMDLINE_DOWNLOAD_FAILED", format!("下载中断: {e}"), None, None)
        })?;
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;

        let pct = ((downloaded as f64 / total_bytes as f64) * 80.0).min(80.0) as u8;
        if pct >= last_pct + 2 || pct == 80 {
            last_pct = pct;
            on_progress(
                pct,
                format!(
                    "正在下载 Command-line Tools ({:.1} MB / {:.1} MB)",
                    downloaded as f64 / 1_048_576.0,
                    total_bytes as f64 / 1_048_576.0
                ),
            );
        }
    }
    file.flush()?;
    drop(file);

    on_progress(84, "下载完成，正在解压至 cmdline-tools/latest ...".to_string());

    let latest_dir = target_sdk_dir.join("cmdline-tools").join("latest");
    if latest_dir.exists() {
        std::fs::remove_dir_all(&latest_dir)?;
    }
    ensure_dir(&latest_dir)?;

    let tmp_zip_clone = tmp_zip.clone();
    let latest_clone = latest_dir.clone();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let zip_file = std::fs::File::open(&tmp_zip_clone)?;
        let mut archive = zip::ZipArchive::new(zip_file).map_err(|e| {
            AppError::coded("CMDLINE_UNZIP_FAILED", format!("解压失败: {e}"), None, None)
        })?;

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| {
                AppError::coded("CMDLINE_UNZIP_FAILED", e.to_string(), None, None)
            })?;
            let raw_name = entry.name().replace('\\', "/");
            // 剥离官方 zip 顶层的 cmdline-tools/ 前缀，落盘至 cmdline-tools/latest/
            let rel = raw_name
                .strip_prefix("cmdline-tools/")
                .unwrap_or(&raw_name);
            if rel.is_empty() || rel.contains("..") {
                continue;
            }
            let out_path = latest_clone.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut out_file = std::fs::File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_file)?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::coded("CMDLINE_UNZIP_FAILED", e.to_string(), None, None))??;

    let _ = std::fs::remove_file(&tmp_zip);

    let sdkmanager = find_sdkmanager(target_sdk_dir).ok_or_else(|| {
        AppError::coded(
            "CMDLINE_UNZIP_FAILED",
            "解压完成但未找到 sdkmanager.bat",
            None,
            None,
        )
    })?;

    on_progress(
        100,
        format!("轻量 Android SDK 初始化完成: {}", sdkmanager.display()),
    );
    Ok(target_sdk_dir.to_path_buf())
}

/// 调用 sdkmanager 安装缺失组件并自动输入 y 同意协议
pub async fn install_android_components<F>(
    settings: &GlobalSettings,
    components: &[String],
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(String, String) + Send,
{
    let sdk_dir = PathBuf::from(&settings.android_sdk_dir);
    let sdkmanager = find_sdkmanager(&sdk_dir).ok_or_else(|| {
        AppError::coded(
            "SDKMANAGER_NOT_FOUND",
            "在当前 ANDROID_HOME 中未找到 sdkmanager.bat",
            Some("请先点击「一键下载轻量 Android SDK」，或选择已安装 Android Studio 的 SDK 目录。".to_string()),
            Some(sdk_dir.to_string_lossy().to_string()),
        )
    })?;

    let envs = crate::core::mise::resolve_runtime_envs(
        settings,
        &settings.mise_root_dir(),
        "temurin-17",
        None,
        None,
    )
    .await
    .unwrap_or_default();

    // 检查是否存在可用 Java（sdkmanager.bat 运行强依赖 JDK）
    let has_java = envs
        .get("JAVA_HOME")
        .map(|j| PathBuf::from(j).join("bin").join("java.exe").exists())
        .unwrap_or(false)
        || std::env::var("PATH")
            .ok()
            .map(|p| std::env::split_paths(&p).any(|d| d.join("java.exe").exists()))
            .unwrap_or(false);

    if !has_java {
        return Err(AppError::coded(
            "JAVA_REQUIRED_FOR_SDKMANAGER",
            "运行 sdkmanager 需要 JDK 17，但尚未检测到可用的 Java 环境",
            Some("请先点击左侧 mise 卡片中 java@temurin-17 右侧的「安装」按钮，装好后再安装 Android SDK 组件。".to_string()),
            None,
        ));
    }

    let mut args = vec![
        "/C".to_string(),
        sdkmanager.to_string_lossy().to_string(),
        format!("--sdk_root={}", sdk_dir.to_string_lossy()),
    ];

    // 若用户配置了 HTTP 代理，按 sdkmanager 规范附加代理参数
    if let Ok(parsed) = reqwest::Url::parse(settings.network.http_proxy.trim()) {
        if let Some(host) = parsed.host_str() {
            args.push("--proxy=http".to_string());
            args.push(format!("--proxy_host={host}"));
            if let Some(port) = parsed.port() {
                args.push(format!("--proxy_port={port}"));
            }
        }
    }

    args.extend(components.iter().cloned());

    let mut cmd = new_hidden_command("cmd.exe");
    cmd.args(&args)
        .envs(envs)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"y\ny\ny\ny\ny\ny\ny\ny\n").await;
    }

    let mut err_buf = Vec::new();
    if let Some(out) = child.stdout.take() {
        let mut reader = BufReader::new(out).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            on_log("stdout".to_string(), line);
        }
    }
    if let Some(err) = child.stderr.take() {
        let mut reader = BufReader::new(err).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            err_buf.push(line.clone());
            on_log("stderr".to_string(), line);
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::coded(
            "SDKMANAGER_FAILED",
            format!("sdkmanager 安装失败（退出码 {:?}）", status.code()),
            Some("请确认左侧已安装 java@temurin-17，若网络受限请在「设置」中配置 HTTP 代理后重试。".to_string()),
            Some(err_buf.join("\n")),
        ));
    }
    Ok(())
}
