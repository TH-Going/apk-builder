use crate::error::{AppError, AppResult};
use crate::models::env::MiseToolStatus;
use crate::models::settings::{GlobalSettings, RuntimeMode};
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, BufReader};

/// 定位可用的 mise 可执行文件路径：优先程序内置 Sidecar，其次托管目录，最后系统 PATH
pub fn resolve_mise_binary(settings: &GlobalSettings) -> Option<PathBuf> {
    if settings.mise.mode == RuntimeMode::ManualPaths {
        return None;
    }

    // 1. 优先内置 Sidecar（Tauri externalBin 在构建与安装时会自动与主程序同目录存放 mise.exe）
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["mise.exe", "mise-x86_64-pc-windows-msvc.exe"] {
                let candidate = dir.join(name);
                if candidate.exists() {
                    return Some(candidate);
                }
                let bin_candidate = dir.join("binaries").join(name);
                if bin_candidate.exists() {
                    return Some(bin_candidate);
                }
            }
        }
    }

    // 开发态 fallback：直接指向 src-tauri/binaries/mise-x86_64-pc-windows-msvc.exe
    let dev_sidecar = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("mise-x86_64-pc-windows-msvc.exe");
    if dev_sidecar.exists() {
        return Some(dev_sidecar);
    }

    // 2. 托管数据目录
    let managed = settings.mise_root_dir().join("bin").join("mise.exe");
    if managed.exists() {
        return Some(managed);
    }

    // 3. 系统 PATH
    if let Ok(path_var) = std::env::var("PATH") {
        for entry in std::env::split_paths(&path_var) {
            let p = entry.join("mise.exe");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// 构造完全隔离的 mise 环境变量（绝不污染系统全局环境）
pub fn build_mise_envs(settings: &GlobalSettings) -> HashMap<String, String> {
    let root = settings.mise_root_dir();
    let data_dir = root.join("data");
    let cache_dir = root.join("cache");
    let config_dir = root.join("config");
    let _ = ensure_dir(&data_dir);
    let _ = ensure_dir(&cache_dir);
    let _ = ensure_dir(&config_dir);

    let mut envs = HashMap::new();
    envs.insert(
        "MISE_DATA_DIR".to_string(),
        data_dir.to_string_lossy().to_string(),
    );
    envs.insert(
        "MISE_CACHE_DIR".to_string(),
        cache_dir.to_string_lossy().to_string(),
    );
    envs.insert(
        "MISE_CONFIG_DIR".to_string(),
        config_dir.to_string_lossy().to_string(),
    );
    envs.insert("MISE_YES".to_string(), "1".to_string());

    if !settings.mise.node_mirror_url.trim().is_empty() {
        envs.insert(
            "MISE_NODE_MIRROR_URL".to_string(),
            settings.mise.node_mirror_url.trim().to_string(),
        );
    }
    if !settings.network.http_proxy.trim().is_empty() {
        let proxy = settings.network.http_proxy.trim().to_string();
        envs.insert("HTTP_PROXY".to_string(), proxy.clone());
        envs.insert("HTTPS_PROXY".to_string(), proxy);
    }
    envs
}

/// 查询 mise 版本号
pub async fn get_mise_version(mise_bin: &Path, settings: &GlobalSettings) -> Option<String> {
    let mut cmd = new_hidden_command(&mise_bin.to_string_lossy());
    cmd.arg("--version").envs(build_mise_envs(settings));
    let out = cmd.output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// 列出推荐工具及在隔离 mise 目录中的安装状态
pub async fn inspect_mise_tools(
    mise_bin: Option<&Path>,
    settings: &GlobalSettings,
) -> Vec<MiseToolStatus> {
    let default_catalog = vec![
        ("java", "temurin-21", "uni-app x 蒸汽模式 (Gradle 9 / AGP 9)"),
        ("java", "temurin-17", "uni-app / uni-app x VDOM (AGP 8.x 推荐)"),
        ("java", "temurin-11", "旧版 AGP 7.x 备用"),
        ("node", "20.18.0", "CLI / Vite 现代 uni-app 构建"),
        ("node", "18.20.4", "Vue2 CLI 历史项目兼容"),
        ("pnpm", "9.12.3", "CLI 项目包管理器"),
    ];

    let mut installed_map: HashMap<String, (String, String)> = HashMap::new();

    if let Some(bin) = mise_bin {
        let mut cmd = new_hidden_command(&bin.to_string_lossy());
        cmd.args(["ls", "--json"]).envs(build_mise_envs(settings));
        if let Ok(out) = cmd.output().await {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    if let Some(obj) = val.as_object() {
                        for (tool_name, arr) in obj {
                            if let Some(items) = arr.as_array() {
                                for item in items {
                                    let installed = item
                                        .get("installed")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(true);
                                    if !installed {
                                        continue;
                                    }
                                    let ver = item
                                        .get("version")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let path = item
                                        .get("install_path")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let key = format!("{tool_name}@{ver}");
                                    installed_map.insert(key, (ver, path));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    default_catalog
        .into_iter()
        .map(|(name, req_ver, used_by)| {
            // 模糊匹配已安装版本前缀（例如 temurin-17 匹配 temurin-17.0.13+11）
            let matched = installed_map.iter().find(|(k, _)| {
                k.starts_with(&format!("{name}@{req_ver}"))
                    || (name == "java" && k.starts_with(&format!("java@{req_ver}")))
            });
            if let Some((_, (actual_ver, install_path))) = matched {
                MiseToolStatus {
                    name: name.to_string(),
                    version: actual_ver.clone(),
                    status: "installed".to_string(),
                    used_by: used_by.to_string(),
                    install_path: Some(install_path.clone()),
                }
            } else {
                MiseToolStatus {
                    name: name.to_string(),
                    version: req_ver.to_string(),
                    status: "missing".to_string(),
                    used_by: used_by.to_string(),
                    install_path: None,
                }
            }
        })
        .collect()
}

/// 异步安装一个或多个 mise 工具（如 ["java@temurin-17", "node@20.18.0"]），实时回调日志
pub async fn install_mise_tools<F>(
    settings: &GlobalSettings,
    tools: &[String],
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(String, String) + Send,
{
    let mise_bin = resolve_mise_binary(settings).ok_or_else(|| {
        AppError::coded(
            "MISE_NOT_FOUND",
            "未检测到 mise.exe",
            Some("请先在「环境与 SDK」页安装 mise，或切换到「复用本机路径」模式。".to_string()),
            None,
        )
    })?;

    if tools.is_empty() {
        return Ok(());
    }

    let mut args = vec!["install".to_string()];
    args.extend(tools.iter().cloned());

    let mut cmd = new_hidden_command(&mise_bin.to_string_lossy());
    cmd.args(&args)
        .envs(build_mise_envs(settings))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    if let Some(out) = stdout {
        let mut reader = BufReader::new(out).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            on_log("stdout".to_string(), line);
        }
    }
    if let Some(err) = stderr {
        let mut reader = BufReader::new(err).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            on_log("stderr".to_string(), line);
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::coded(
            "MISE_INSTALL_FAILED",
            format!("mise 安装工具失败（退出码 {:?}）", status.code()),
            Some("请检查网络连接，或在「设置」中配置 HTTP 代理 / 国内 Node 镜像后重试。".to_string()),
            None,
        ));
    }
    Ok(())
}

/// 为指定工作区生成 mise.toml 并通过 `mise env --json` 拿到精确环境变量表
pub async fn resolve_runtime_envs(
    settings: &GlobalSettings,
    workspace_dir: &Path,
    java_version: &str,
    node_version: Option<&str>,
    pnpm_version: Option<&str>,
) -> AppResult<HashMap<String, String>> {
    let mut result_envs: HashMap<String, String> = std::env::vars().collect();

    // 注入 Android SDK 与全局缓存目录（全部收口到工具数据根目录，不占用 C 盘）
    if !settings.android_sdk_dir.trim().is_empty() {
        result_envs.insert(
            "ANDROID_HOME".to_string(),
            settings.android_sdk_dir.trim().to_string(),
        );
        result_envs.insert(
            "ANDROID_SDK_ROOT".to_string(),
            settings.android_sdk_dir.trim().to_string(),
        );
    }

    let gradle_home = settings.gradle_user_home_dir();
    let _ = ensure_dir(&gradle_home);
    result_envs.insert(
        "GRADLE_USER_HOME".to_string(),
        gradle_home.to_string_lossy().to_string(),
    );

    let android_user_home = settings.android_user_home_dir();
    let _ = ensure_dir(&android_user_home);
    result_envs.insert(
        "ANDROID_USER_HOME".to_string(),
        android_user_home.to_string_lossy().to_string(),
    );

    let npm_cache = settings.data_root_path().join("runtime").join("npm-cache");
    let _ = ensure_dir(&npm_cache);
    result_envs.insert(
        "npm_config_cache".to_string(),
        npm_cache.to_string_lossy().to_string(),
    );

    // 透传代理
    if !settings.network.http_proxy.trim().is_empty() {
        let p = settings.network.http_proxy.trim().to_string();
        result_envs.insert("HTTP_PROXY".to_string(), p.clone());
        result_envs.insert("HTTPS_PROXY".to_string(), p);
    }

    // 手动路径兜底模式
    if settings.mise.mode == RuntimeMode::ManualPaths {
        let mut extra_paths = Vec::new();
        if let Some(ref jh) = settings.mise.manual_java_home {
            if !jh.trim().is_empty() {
                result_envs.insert("JAVA_HOME".to_string(), jh.trim().to_string());
                extra_paths.push(PathBuf::from(jh.trim()).join("bin"));
            }
        }
        if let Some(ref nd) = settings.mise.manual_node_dir {
            if !nd.trim().is_empty() {
                extra_paths.push(PathBuf::from(nd.trim()));
            }
        }
        if !extra_paths.is_empty() {
            prepend_path(&mut result_envs, &extra_paths);
        }
        return Ok(result_envs);
    }

    // 使用 mise env --json 精准解析工具链环境
    if let Some(mise_bin) = resolve_mise_binary(settings) {
        ensure_dir(workspace_dir)?;
        let mut toml_lines = vec!["[tools]".to_string()];
        if !java_version.trim().is_empty() {
            toml_lines.push(format!("java = \"{}\"", java_version.trim()));
        }
        if let Some(nv) = node_version {
            if !nv.trim().is_empty() {
                toml_lines.push(format!("node = \"{}\"", nv.trim()));
            }
        }
        if let Some(pv) = pnpm_version {
            if !pv.trim().is_empty() {
                toml_lines.push(format!("pnpm = \"{}\"", pv.trim()));
            }
        }
        std::fs::write(workspace_dir.join("mise.toml"), toml_lines.join("\n"))?;

        let mut cmd = new_hidden_command(&mise_bin.to_string_lossy());
        cmd.args(["env", "--json"])
            .current_dir(workspace_dir)
            .envs(build_mise_envs(settings));

        if let Ok(out) = cmd.output().await {
            if out.status.success() {
                if let Ok(map) = serde_json::from_slice::<HashMap<String, String>>(&out.stdout) {
                    for (k, v) in map {
                        result_envs.insert(k, v);
                    }
                }
            }
        }
    }

    Ok(result_envs)
}

fn prepend_path(envs: &mut HashMap<String, String>, extras: &[PathBuf]) {
    let existing = envs
        .get("PATH")
        .or_else(|| envs.get("Path"))
        .cloned()
        .unwrap_or_default();
    let mut paths: Vec<PathBuf> = extras.to_vec();
    paths.extend(std::env::split_paths(&existing));
    if let Ok(joined) = std::env::join_paths(paths) {
        let val = joined.to_string_lossy().to_string();
        envs.insert("PATH".to_string(), val.clone());
        envs.insert("Path".to_string(), val);
    }
}
