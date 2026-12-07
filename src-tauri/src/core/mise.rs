use crate::error::{AppError, AppResult};
use crate::models::env::MiseToolStatus;
use crate::models::settings::{GlobalSettings, RuntimeMode};
use crate::utils::paths::{ensure_dir, write_if_changed};
use crate::utils::process::{new_hidden_command, run_streaming_command};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tokio::io::AsyncWriteExt;

/// 进程内缓存 mise 版本号（按可执行路径 + mtime 索引，避免反复冷启 exe）
fn version_cache() -> &'static Mutex<HashMap<(PathBuf, u128), String>> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, u128), String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 定位可用的 mise 可执行文件路径：优先托管目录，其次程序旁侧，最后系统 PATH
pub fn resolve_mise_binary(settings: &GlobalSettings) -> Option<PathBuf> {
    if settings.mise.mode == RuntimeMode::ManualPaths {
        return None;
    }

    // 1. 优先托管数据目录（按需下载持久化路径）
    let managed = settings.mise_root_dir().join("bin").join("mise.exe");
    if managed.exists() {
        return Some(managed);
    }

    // 2. 兼容历史版本旁侧或开发态目录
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

    let dev_sidecar = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join("mise-x86_64-pc-windows-msvc.exe");
    if dev_sidecar.exists() {
        return Some(dev_sidecar);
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

/// 按需下载最新 Windows x64 mise.exe 至托管目录 `<data_root>/runtime/mise/bin/mise.exe`
pub async fn ensure_mise_binary<F>(
    settings: &GlobalSettings,
    mut on_log: F,
) -> AppResult<PathBuf>
where
    F: FnMut(String, String) + Send,
{
    if let Some(existing) = resolve_mise_binary(settings) {
        return Ok(existing);
    }

    let bin_dir = settings.mise_root_dir().join("bin");
    ensure_dir(&bin_dir)?;
    let target_exe = bin_dir.join("mise.exe");

    on_log(
        "stdout".to_string(),
        "未检测到本地 mise.exe，正在按需从 GitHub Releases 下载并托管至本地运行时目录...".to_string(),
    );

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

    let release: serde_json::Value = client
        .get("https://api.github.com/repos/jdx/mise/releases/latest")
        .send()
        .await
        .map_err(|e| {
            AppError::coded(
                "MISE_DOWNLOAD_FAILED",
                format!("查询 mise 最新版本失败: {e}"),
                Some("请检查网络连接，或在「系统设置 → 镜像与代理」配置 HTTP 代理后重试。".to_string()),
                None,
            )
        })?
        .error_for_status()
        .map_err(|e| {
            AppError::coded(
                "MISE_DOWNLOAD_FAILED",
                format!("GitHub API 返回异常: {e}"),
                Some("可稍后重试或配置代理，也可在「系统设置 → 环境与 SDK」切换为「复用本机路径」模式。".to_string()),
                None,
            )
        })?
        .json()
        .await
        .map_err(|e| AppError::coded("MISE_DOWNLOAD_FAILED", format!("解析 mise 发布信息失败: {e}"), None, None))?;

    let download_url = release
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter().find_map(|item| {
                let name = item.get("name")?.as_str()?;
                if name.ends_with("windows-x64.zip") {
                    item.get("browser_download_url")?.as_str().map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| {
            AppError::coded(
                "MISE_DOWNLOAD_FAILED",
                "未在 jdx/mise 最新 Release 中找到 windows-x64.zip",
                None,
                None,
            )
        })?;

    on_log("stdout".to_string(), format!("正在下载: {download_url}"));

    let resp = client
        .get(&download_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| {
            AppError::coded(
                "MISE_DOWNLOAD_FAILED",
                format!("下载 mise 压缩包失败: {e}"),
                Some("请检查网络或 HTTP 代理设置。".to_string()),
                None,
            )
        })?;

    let tmp_zip = bin_dir.join("mise-download.zip.tmp");
    let download_res: AppResult<()> = async {
        let mut file = tokio::fs::File::create(&tmp_zip).await?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut last_mb: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| {
                AppError::coded("MISE_DOWNLOAD_FAILED", format!("下载中断: {e}"), None, None)
            })?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            let mb = downloaded / (10 * 1024 * 1024);
            if mb > last_mb {
                last_mb = mb;
                on_log(
                    "stdout".to_string(),
                    format!("  已下载 {:.1} MB...", downloaded as f64 / 1_048_576.0),
                );
            }
        }
        file.flush().await?;
        Ok(())
    }
    .await;

    if let Err(e) = download_res {
        let _ = std::fs::remove_file(&tmp_zip);
        return Err(e);
    }

    on_log("stdout".to_string(), "下载完成，正在解压 mise.exe ...".to_string());
    let tmp_zip_clone = tmp_zip.clone();
    let target_clone = target_exe.clone();
    let extract_res = tokio::task::spawn_blocking(move || -> AppResult<()> {
        let f = std::fs::File::open(&tmp_zip_clone)?;
        let mut archive = zip::ZipArchive::new(f).map_err(|e| {
            AppError::coded("MISE_UNZIP_FAILED", format!("解压 mise 失败: {e}"), None, None)
        })?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| {
                AppError::coded("MISE_UNZIP_FAILED", e.to_string(), None, None)
            })?;
            let name = entry.name().replace('\\', "/");
            if name.ends_with("/mise.exe") || name == "mise.exe" {
                let tmp_exe = target_clone.with_extension("exe.tmp");
                let mut out = std::fs::File::create(&tmp_exe)?;
                std::io::copy(&mut entry, &mut out)?;
                drop(out);
                if target_clone.exists() {
                    let _ = std::fs::remove_file(&target_clone);
                }
                std::fs::rename(&tmp_exe, &target_clone)?;
                return Ok(());
            }
        }
        Err(AppError::coded(
            "MISE_UNZIP_FAILED",
            "压缩包中未找到 mise.exe",
            None,
            None,
        ))
    })
    .await
    .map_err(|e| AppError::coded("MISE_UNZIP_FAILED", e.to_string(), None, None))?;

    let _ = std::fs::remove_file(&tmp_zip);
    extract_res?;

    on_log(
        "stdout".to_string(),
        format!("mise 已按需托管完成: {}", target_exe.display()),
    );
    Ok(target_exe)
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

/// 查询 mise 版本号（带进程内缓存，避免每次环境检测都重复冷启大体积 exe）
pub async fn get_mise_version(mise_bin: &Path, settings: &GlobalSettings) -> Option<String> {
    let mtime = std::fs::metadata(mise_bin)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (mise_bin.to_path_buf(), mtime);
    if let Some(cached) = version_cache().lock().unwrap().get(&key).cloned() {
        return Some(cached);
    }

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
        version_cache().lock().unwrap().insert(key, text.clone());
        Some(text)
    }
}

/// 纯 Rust 零冷启直扫 `<MISE_DATA_DIR>/installs/<tool>/<ver>`（毫秒级，不拉起 mise.exe）
fn scan_mise_installs_dir(settings: &GlobalSettings) -> HashMap<String, (String, PathBuf)> {
    let mut map = HashMap::new();
    let installs_root = settings.mise_root_dir().join("data").join("installs");
    if !installs_root.exists() {
        return map;
    }

    for tool in ["java", "node", "pnpm"] {
        let tool_dir = installs_root.join(tool);
        if let Ok(entries) = std::fs::read_dir(&tool_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let ver = entry.file_name().to_string_lossy().to_string();
                if ver.starts_with('.') || ver.eq_ignore_ascii_case("latest") {
                    continue;
                }
                // 验证该目录下确实存在有效可执行文件，过滤残缺安装目录
                let valid = match tool {
                    "java" => resolve_java_home_in_install(&path).is_some(),
                    "node" => resolve_tool_bin_dir(&path, "node.exe").is_some(),
                    "pnpm" => {
                        resolve_tool_bin_dir(&path, "pnpm.exe").is_some()
                            || resolve_tool_bin_dir(&path, "pnpm.cmd").is_some()
                            || resolve_tool_bin_dir(&path, "pnpm").is_some()
                    }
                    _ => true,
                };
                if valid {
                    map.insert(format!("{tool}@{ver}"), (ver, path));
                }
            }
        }
    }
    map
}

/// 在 mise 的 java 安装目录中定位真实 JAVA_HOME（兼容根目录下多一层 jdk-xxx 子目录）
fn resolve_java_home_in_install(install_dir: &Path) -> Option<PathBuf> {
    if install_dir.join("bin").join("java.exe").exists() {
        return Some(install_dir.to_path_buf());
    }
    if let Ok(entries) = std::fs::read_dir(install_dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() && p.join("bin").join("java.exe").exists() {
                return Some(p);
            }
        }
    }
    None
}

/// 在 mise 的 node / pnpm 安装目录中定位包含目标可执行文件的目录
fn resolve_tool_bin_dir(install_dir: &Path, exe_name: &str) -> Option<PathBuf> {
    for cand in [install_dir.to_path_buf(), install_dir.join("bin")] {
        if cand.join(exe_name).exists() {
            return Some(cand);
        }
    }
    if let Ok(entries) = std::fs::read_dir(install_dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.join(exe_name).exists() {
                    return Some(p);
                }
                if p.join("bin").join(exe_name).exists() {
                    return Some(p.join("bin"));
                }
            }
        }
    }
    None
}

/// 列出推荐工具及在隔离 mise 目录中的安装状态（纯文件系统扫描，毫秒级零进程开销）
pub async fn inspect_mise_tools(
    _mise_bin: Option<&Path>,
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

    let settings_cloned = settings.clone();
    let installed_map = tokio::task::spawn_blocking(move || scan_mise_installs_dir(&settings_cloned))
        .await
        .unwrap_or_default();

    default_catalog
        .into_iter()
        .map(|(name, req_ver, used_by)| {
            let matched = match_installed_tool(&installed_map, name, req_ver);
            if let Some((actual_ver, install_path)) = matched {
                MiseToolStatus {
                    name: name.to_string(),
                    version: actual_ver,
                    status: "installed".to_string(),
                    used_by: used_by.to_string(),
                    install_path: Some(install_path.to_string_lossy().to_string()),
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

/// 纯 Rust 同步检测托管目录中是否已安装指定工具与版本
pub fn is_tool_installed(settings: &GlobalSettings, tool: &str, req_ver: &str) -> bool {
    if settings.mise.mode == RuntimeMode::ManualPaths {
        return false;
    }
    let installed_map = scan_mise_installs_dir(settings);
    match_installed_tool(&installed_map, tool, req_ver).is_some()
}

fn match_installed_tool(
    installed_map: &HashMap<String, (String, PathBuf)>,
    tool: &str,
    req_ver: &str,
) -> Option<(String, PathBuf)> {
    let req = req_ver.trim();
    if req.is_empty() {
        return None;
    }
    let exact_key = format!("{tool}@{req}");
    if let Some((ver, path)) = installed_map.get(&exact_key) {
        return Some((ver.clone(), path.clone()));
    }
    let prefix = format!("{tool}@{req}");
    let mut candidates: Vec<&(String, PathBuf)> = installed_map
        .iter()
        .filter(|(k, _)| {
            k.starts_with(&prefix)
                || (tool == "node" && req.split('.').count() == 1 && k.starts_with(&format!("node@{req}.")))
                || (tool == "pnpm" && req.split('.').count() == 1 && k.starts_with(&format!("pnpm@{req}.")))
        })
        .map(|(_, v)| v)
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.first().map(|(v, p)| (v.clone(), p.clone()))
}

/// 异步安装一个或多个 mise 工具（如 ["java@temurin-17", "node@20.18.0"]），自动按需获取 mise 并并发读取双管道
pub async fn install_mise_tools<F>(
    settings: &GlobalSettings,
    tools: &[String],
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(String, String) + Send,
{
    if tools.is_empty() {
        return Ok(());
    }

    let mise_bin = ensure_mise_binary(settings, &mut on_log).await?;

    let mut args = vec!["install".to_string()];
    args.extend(tools.iter().cloned());

    let mut cmd = new_hidden_command(&mise_bin.to_string_lossy());
    cmd.args(&args).envs(build_mise_envs(settings));

    let status = run_streaming_command(cmd, None, None, None, |is_err, line| {
        on_log(
            if is_err { "stderr" } else { "stdout" }.to_string(),
            line,
        );
    })
    .await?;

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

/// 大小写不敏感地写入环境变量（避免 Windows 同时出现 `Path` 与 `PATH` 冲突键）
fn set_env_ci(envs: &mut HashMap<String, String>, key: &str, value: String) {
    let existing_key = envs
        .keys()
        .find(|k| k.eq_ignore_ascii_case(key))
        .cloned();
    if let Some(ek) = existing_key {
        envs.remove(&ek);
    }
    envs.insert(key.to_string(), value);
}

/// 为指定工作区解析精确环境变量表：
/// 优先纯 Rust 毫秒级直读 `<MISE_DATA_DIR>/installs`，全部命中时零进程启动；
/// 仅当托管目录未命中所需版本且本地存在 `mise.exe` 时才回退 `mise env --json`。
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
        set_env_ci(
            &mut result_envs,
            "ANDROID_HOME",
            settings.android_sdk_dir.trim().to_string(),
        );
        set_env_ci(
            &mut result_envs,
            "ANDROID_SDK_ROOT",
            settings.android_sdk_dir.trim().to_string(),
        );
    }

    let gradle_home = settings.gradle_user_home_dir();
    let _ = ensure_dir(&gradle_home);
    set_env_ci(
        &mut result_envs,
        "GRADLE_USER_HOME",
        gradle_home.to_string_lossy().to_string(),
    );

    let android_user_home = settings.android_user_home_dir();
    let _ = ensure_dir(&android_user_home);
    set_env_ci(
        &mut result_envs,
        "ANDROID_USER_HOME",
        android_user_home.to_string_lossy().to_string(),
    );

    let npm_cache = settings.data_root_path().join("runtime").join("npm-cache");
    let _ = ensure_dir(&npm_cache);
    set_env_ci(
        &mut result_envs,
        "npm_config_cache",
        npm_cache.to_string_lossy().to_string(),
    );

    // 透传代理
    if !settings.network.http_proxy.trim().is_empty() {
        let p = settings.network.http_proxy.trim().to_string();
        set_env_ci(&mut result_envs, "HTTP_PROXY", p.clone());
        set_env_ci(&mut result_envs, "HTTPS_PROXY", p);
    }

    // 手动路径兜底模式
    if settings.mise.mode == RuntimeMode::ManualPaths {
        let mut extra_paths = Vec::new();
        if let Some(ref jh) = settings.mise.manual_java_home {
            if !jh.trim().is_empty() {
                set_env_ci(&mut result_envs, "JAVA_HOME", jh.trim().to_string());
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

    // 快速通道：零进程直读 `<MISE_DATA_DIR>/installs`
    let installed_map = scan_mise_installs_dir(settings);
    let mut extra_paths: Vec<PathBuf> = Vec::new();
    let mut all_resolved_fast = true;

    if !java_version.trim().is_empty() {
        if let Some((_, install_dir)) = match_installed_tool(&installed_map, "java", java_version) {
            if let Some(jh) = resolve_java_home_in_install(&install_dir) {
                extra_paths.push(jh.join("bin"));
                set_env_ci(
                    &mut result_envs,
                    "JAVA_HOME",
                    jh.to_string_lossy().to_string(),
                );
            } else {
                all_resolved_fast = false;
            }
        } else {
            all_resolved_fast = false;
        }
    }

    if let Some(nv) = node_version.filter(|s| !s.trim().is_empty()) {
        if let Some((_, install_dir)) = match_installed_tool(&installed_map, "node", nv) {
            if let Some(bin_dir) = resolve_tool_bin_dir(&install_dir, "node.exe") {
                extra_paths.push(bin_dir);
            } else {
                all_resolved_fast = false;
            }
        } else {
            all_resolved_fast = false;
        }
    }

    if let Some(pv) = pnpm_version.filter(|s| !s.trim().is_empty()) {
        if let Some((_, install_dir)) = match_installed_tool(&installed_map, "pnpm", pv) {
            if let Some(bin_dir) = resolve_tool_bin_dir(&install_dir, "pnpm.exe")
                .or_else(|| resolve_tool_bin_dir(&install_dir, "pnpm.cmd"))
                .or_else(|| resolve_tool_bin_dir(&install_dir, "pnpm"))
            {
                extra_paths.push(bin_dir);
            } else {
                all_resolved_fast = false;
            }
        } else {
            all_resolved_fast = false;
        }
    }

    if !extra_paths.is_empty() {
        prepend_path(&mut result_envs, &extra_paths);
    }

    if all_resolved_fast {
        return Ok(result_envs);
    }

    // 回退通道：仅当直扫未命中全部所需工具时才调用 `mise env --json`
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
        let _ = write_if_changed(&workspace_dir.join("mise.toml"), toml_lines.join("\n"));

        let mut cmd = new_hidden_command(&mise_bin.to_string_lossy());
        cmd.args(["env", "--json"])
            .current_dir(workspace_dir)
            .envs(build_mise_envs(settings));

        if let Ok(out) = cmd.output().await {
            if out.status.success() {
                if let Ok(map) = serde_json::from_slice::<HashMap<String, String>>(&out.stdout) {
                    for (k, v) in map {
                        set_env_ci(&mut result_envs, &k, v);
                    }
                }
            }
        }
    }

    Ok(result_envs)
}

/// 同步解析可用的 JAVA_HOME（用于在无构建上下文时执行 `gradle --stop` 等维护命令）
pub fn resolve_any_java_home_sync(
    settings: &GlobalSettings,
    preferred_java: Option<&str>,
) -> Option<PathBuf> {
    if settings.mise.mode == RuntimeMode::ManualPaths {
        if let Some(ref jh) = settings.mise.manual_java_home {
            let trimmed = jh.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.exists() {
                    return Some(p);
                }
            }
        }
    } else {
        let installed_map = scan_mise_installs_dir(settings);
        let mut candidates: Vec<&str> = Vec::new();
        if let Some(pref) = preferred_java.map(str::trim).filter(|s| !s.is_empty()) {
            candidates.push(pref);
        }
        candidates.extend(["temurin-21", "temurin-17", "temurin-11"]);

        for req in candidates {
            if let Some((_, install_dir)) = match_installed_tool(&installed_map, "java", req) {
                if let Some(jh) = resolve_java_home_in_install(&install_dir) {
                    return Some(jh);
                }
            }
        }

        let mut any_java: Vec<_> = installed_map
            .iter()
            .filter(|(k, _)| k.starts_with("java@"))
            .map(|(_, v)| v)
            .collect();
        any_java.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, install_dir) in any_java {
            if let Some(jh) = resolve_java_home_in_install(install_dir) {
                return Some(jh);
            }
        }
    }

    if let Ok(env_jh) = std::env::var("JAVA_HOME") {
        let trimmed = env_jh.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn prepend_path(envs: &mut HashMap<String, String>, extras: &[PathBuf]) {
    let existing = envs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let mut paths: Vec<PathBuf> = extras.to_vec();
    paths.extend(std::env::split_paths(&existing));
    if let Ok(joined) = std::env::join_paths(paths) {
        let val = joined.to_string_lossy().to_string();
        set_env_ci(envs, "PATH", val);
    }
}
