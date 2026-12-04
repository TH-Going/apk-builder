use crate::core::mise;
use crate::error::{AppError, AppResult};
use crate::models::settings::GlobalSettings;
use crate::utils::paths::ensure_dir;
use crate::utils::process::new_hidden_command;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Debug, Clone)]
pub struct ResolvedUniCompiler {
    pub source_label: String,
    pub compiler_dir: PathBuf,
    pub uni_bin_js: PathBuf,
    pub node_exe: PathBuf,
    pub hx_app_root: Option<PathBuf>,
}

/// 扫描常见本机 HBuilderX 安装根目录（零配置自动发现，免打开 HBuilderX 窗口）
pub fn detect_local_hbuilderx_root(settings: &GlobalSettings) -> Option<PathBuf> {
    // 1. 若用户在设置里填过 cli.exe 或目录，优先检查
    let configured = settings.hbuilderx_cli_path.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        let root = if p.is_file() {
            p.parent().map(|d| d.to_path_buf())
        } else {
            Some(p)
        };
        if let Some(r) = root {
            if r.join("plugins").join("uniapp-cli-vite").exists() {
                return Some(r);
            }
        }
    }

    // 2. 常见固定路径
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from(r"D:\App\HBuilderX"),
        PathBuf::from(r"D:\HBuilderX"),
        PathBuf::from(r"C:\HBuilderX"),
        PathBuf::from(r"D:\Programs\HBuilderX"),
        PathBuf::from(r"D:\software\HBuilderX"),
        PathBuf::from(r"D:\Tools\HBuilderX"),
        PathBuf::from(r"E:\HBuilderX"),
        PathBuf::from(r"E:\App\HBuilderX"),
        PathBuf::from(r"C:\Program Files\HBuilderX"),
    ];
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("Programs").join("HBuilderX"));
    }

    for c in candidates {
        if c.join("plugins").join("uniapp-cli-vite").exists() {
            return Some(c);
        }
    }

    // 3. 轻量扫描 D:\ 与 C:\ 下常见二级应用目录
    for drive in [r"D:\", r"C:\"] {
        if let Ok(entries) = std::fs::read_dir(drive) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.contains("hbuilder") && p.join("plugins").join("uniapp-cli-vite").exists() {
                    return Some(p);
                }
                if matches!(
                    name.as_str(),
                    "app" | "apps" | "software" | "programs" | "tools" | "dev" | "dcloud"
                ) {
                    if let Ok(sub) = std::fs::read_dir(&p) {
                        for s in sub.flatten() {
                            let sp = s.path();
                            if sp.is_dir() && sp.join("plugins").join("uniapp-cli-vite").exists() {
                                return Some(sp);
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

/// 定位无头 uni-app (Vite/Vue3) 编译器：优先工具独立托管目录，其次本机自动发现的 HBuilderX 内置编译器
pub fn resolve_headless_compiler(
    settings: &GlobalSettings,
    runtime_envs: Option<&HashMap<String, String>>,
) -> Option<ResolvedUniCompiler> {
    // 1. 优先检测工具独立托管编译器（<DataRoot>/runtime/uni-compiler）
    let managed_dir = settings.data_root_path().join("runtime").join("uni-compiler");
    let managed_uni_js = managed_dir
        .join("node_modules")
        .join("@dcloudio")
        .join("vite-plugin-uni")
        .join("bin")
        .join("uni.js");
    if managed_uni_js.exists() {
        if let Some(node) = find_node_exe(None, runtime_envs) {
            return Some(ResolvedUniCompiler {
                source_label: "独立托管编译器（免装 HBuilderX）".to_string(),
                compiler_dir: managed_dir,
                uni_bin_js: managed_uni_js,
                node_exe: node,
                hx_app_root: None,
            });
        }
    }

    // 2. 自动发现本机 HBuilderX 插件目录中的无头编译器（无需打开 HBuilderX 窗口）
    if let Some(hx_root) = detect_local_hbuilderx_root(settings) {
        let cli_dir = hx_root.join("plugins").join("uniapp-cli-vite");
        let uni_js = cli_dir
            .join("node_modules")
            .join("@dcloudio")
            .join("vite-plugin-uni")
            .join("bin")
            .join("uni.js");
        if uni_js.exists() {
            if let Some(node) = find_node_exe(Some(&hx_root), runtime_envs) {
                return Some(ResolvedUniCompiler {
                    source_label: format!(
                        "本机 HBuilderX 无头编译器（免开窗口）"
                    ),
                    compiler_dir: cli_dir,
                    uni_bin_js: uni_js,
                    node_exe: node,
                    hx_app_root: Some(hx_root),
                });
            }
        }
    }

    None
}

/// 定位 uni-app x 无头编译器：优先本机 HBuilderX（支持最新 5.38 / Vapor 蒸汽模式），再回落独立托管编译器
pub fn resolve_uniappx_compiler(
    settings: &GlobalSettings,
    runtime_envs: Option<&HashMap<String, String>>,
) -> Option<ResolvedUniCompiler> {
    // 1. 优先本机 HBuilderX 内置 uniapp-cli-vite（确保支持最新 uni-app x / Vapor 蒸汽模式）
    if let Some(hx_root) = detect_local_hbuilderx_root(settings) {
        let cli_dir = hx_root.join("plugins").join("uniapp-cli-vite");
        let uni_js = cli_dir
            .join("node_modules")
            .join("@dcloudio")
            .join("vite-plugin-uni")
            .join("bin")
            .join("uni.js");
        if uni_js.exists() {
            if let Some(node) = find_node_exe(Some(&hx_root), runtime_envs) {
                return Some(ResolvedUniCompiler {
                    source_label: "本机 HBuilderX 无头编译器（免开窗口）".to_string(),
                    compiler_dir: cli_dir,
                    uni_bin_js: uni_js,
                    node_exe: node,
                    hx_app_root: Some(hx_root),
                });
            }
        }
    }

    // 2. 回落至常规无头编译器解析
    resolve_headless_compiler(settings, runtime_envs)
}

fn find_node_exe(
    hx_root: Option<&Path>,
    runtime_envs: Option<&HashMap<String, String>>,
) -> Option<PathBuf> {
    // 若使用 HBuilderX 内置插件，优先匹配其自带 Node（避免 esbuild/rollup 原生二进制版本冲突）
    if let Some(hx) = hx_root {
        for rel in [
            ["plugins", "node18", "node.exe"],
            ["plugins", "node", "node.exe"],
        ] {
            let candidate = hx.join(rel[0]).join(rel[1]).join(rel[2]);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    // 其次从 mise 注入的 PATH 查找
    if let Some(envs) = runtime_envs {
        if let Some(path_var) = envs.get("PATH").or_else(|| envs.get("Path")) {
            for dir in std::env::split_paths(path_var) {
                let p = dir.join("node.exe");
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }

    // 最后回退系统 PATH
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("node.exe");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// 一键安装独立托管的 uni-app Vite 无头编译器（适用于完全未安装 HBuilderX 的电脑）
pub async fn install_managed_uni_compiler<F>(
    settings: &GlobalSettings,
    mut on_log: F,
) -> AppResult<PathBuf>
where
    F: FnMut(String, String) + Send,
{
    let target_dir = settings.data_root_path().join("runtime").join("uni-compiler");
    ensure_dir(&target_dir)?;

    let pkg_json = r#"{
  "name": "apk-builder-uni-compiler",
  "private": true,
  "version": "1.0.0",
  "dependencies": {
    "@dcloudio/uni-app": "3.0.0-4050720250325001",
    "@dcloudio/uni-app-plus": "3.0.0-4050720250325001",
    "@dcloudio/uni-components": "3.0.0-4050720250325001",
    "@dcloudio/vite-plugin-uni": "3.0.0-4050720250325001",
    "vite": "5.2.8",
    "vue": "3.4.21",
    "pinia": "2.1.7"
  }
}
"#;
    let vite_cfg = r#"import { defineConfig } from "vite";
import uni from "@dcloudio/vite-plugin-uni";

export default defineConfig({
  plugins: [uni()],
});
"#;
    std::fs::write(target_dir.join("package.json"), pkg_json)?;
    std::fs::write(target_dir.join("vite.config.js"), vite_cfg)?;

    let envs = mise::resolve_runtime_envs(
        settings,
        &target_dir,
        "temurin-17",
        Some("20.18.0"),
        Some("9"),
    )
    .await?;

    let registry = "https://registry.npmmirror.com";
    on_log(
        "stdout".to_string(),
        format!(
            "正在初始化独立托管 uni-app 编译器至 {} (镜像: {registry})...",
            target_dir.display()
        ),
    );

    let mut cmd = new_hidden_command("cmd.exe");
    cmd.args(["/C", "npm", "install", "--registry", registry, "--no-audit", "--no-fund"])
        .current_dir(&target_dir)
        .envs(envs)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    if let Some(out) = child.stdout.take() {
        let mut r = BufReader::new(out).lines();
        while let Ok(Some(line)) = r.next_line().await {
            on_log("stdout".to_string(), line);
        }
    }
    if let Some(err) = child.stderr.take() {
        let mut r = BufReader::new(err).lines();
        while let Ok(Some(line)) = r.next_line().await {
            on_log("stderr".to_string(), line);
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::coded(
            "UNI_COMPILER_INSTALL_FAILED",
            "安装独立 uni-app 编译器失败",
            Some("请先在左侧 mise 卡片安装 node@20.18.0，并检查网络/代理后重试。".to_string()),
            None,
        ));
    }

    Ok(target_dir)
}

/// 纯无头调用 uni-app 编译器直接把项目源码编译为标准离线打包 www 目录（零窗口、免开 HBuilderX）
pub async fn compile_uniapp_headless<F>(
    compiler: &ResolvedUniCompiler,
    project_dir: &Path,
    output_www_dir: &Path,
    runtime_envs: &HashMap<String, String>,
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(&str, String) + Send,
{
    if output_www_dir.exists() {
        std::fs::remove_dir_all(output_www_dir)?;
    }
    ensure_dir(output_www_dir)?;

    let mut envs = runtime_envs.clone();
    envs.insert(
        "UNI_INPUT_DIR".to_string(),
        project_dir.to_string_lossy().to_string(),
    );
    envs.insert(
        "UNI_OUTPUT_DIR".to_string(),
        output_www_dir.to_string_lossy().to_string(),
    );
    envs.insert("UNI_PLATFORM".to_string(), "app".to_string());
    envs.insert("UNI_APP_PLATFORM".to_string(), "android".to_string());
    envs.insert("NODE_ENV".to_string(), "production".to_string());
    envs.insert(
        "UNI_CLI_CONTEXT".to_string(),
        compiler.compiler_dir.to_string_lossy().to_string(),
    );
    if let Some(ref hx) = compiler.hx_app_root {
        envs.insert("HX_APP_ROOT".to_string(), hx.to_string_lossy().to_string());
    }

    on_log(
        "info",
        format!(
            "  使用{}无头编译前端源码: {}",
            compiler.source_label,
            project_dir.display()
        ),
    );

    let mut cmd = new_hidden_command(&compiler.node_exe.to_string_lossy());
    cmd.args([
        compiler.uni_bin_js.to_string_lossy().as_ref(),
        "build",
        "-p",
        "app",
    ])
    .current_dir(&compiler.compiler_dir)
    .envs(&envs)
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    if let Some(out) = child.stdout.take() {
        let mut r = BufReader::new(out).lines();
        while let Ok(Some(line)) = r.next_line().await {
            if !line.trim().is_empty() {
                on_log("info", line);
            }
        }
    }
    if let Some(err) = child.stderr.take() {
        let mut r = BufReader::new(err).lines();
        while let Ok(Some(line)) = r.next_line().await {
            if !line.trim().is_empty() {
                on_log("warn", line);
            }
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::coded(
            "HEADLESS_UNI_BUILD_FAILED",
            format!("前端源码无头编译失败（退出码 {:?}）", status.code()),
            Some("请查看上方前端编译日志定位语法或依赖错误；若为 Vue 2 老项目，请改用已导出的 unpackage/resources 目录。".to_string()),
            None,
        ));
    }

    if !output_www_dir.join("manifest.json").exists() {
        return Err(AppError::coded(
            "HEADLESS_UNI_OUTPUT_MISSING",
            "无头编译完成但未在输出目录检测到 manifest.json",
            Some("请检查项目根目录是否包含有效的 manifest.json 与 pages.json。".to_string()),
            None,
        ));
    }

    Ok(())
}

/// 纯无头调用 uni-app x 编译器构建 Android 产物（同时支持 Vapor 蒸汽模式与 VDOM 模式）
pub async fn compile_uniappx_headless<F>(
    compiler: &ResolvedUniCompiler,
    project_dir: &Path,
    output_dir: &Path,
    is_vapor: bool,
    runtime_envs: &HashMap<String, String>,
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(&str, String) + Send,
{
    if output_dir.exists() {
        std::fs::remove_dir_all(output_dir)?;
    }
    ensure_dir(output_dir)?;

    let mut envs = runtime_envs.clone();
    envs.insert(
        "UNI_INPUT_DIR".to_string(),
        project_dir.to_string_lossy().to_string(),
    );
    envs.insert(
        "UNI_OUTPUT_DIR".to_string(),
        output_dir.to_string_lossy().to_string(),
    );
    envs.insert(
        "UNI_PLATFORM".to_string(),
        if is_vapor { "app" } else { "app-android" }.to_string(),
    );
    envs.insert("UNI_APP_PLATFORM".to_string(), "android".to_string());
    envs.insert("UNI_UTS_PLATFORM".to_string(), "app-android".to_string());
    envs.insert("UNI_APP_X".to_string(), "true".to_string());
    if is_vapor {
        envs.insert("UNI_APP_X_VAPOR".to_string(), "true".to_string());
    } else {
        envs.remove("UNI_APP_X_VAPOR");
        envs.remove("UNI_APP_X_DOM2");
    }
    envs.insert("NODE_ENV".to_string(), "production".to_string());
    envs.insert(
        "UNI_CLI_CONTEXT".to_string(),
        compiler.compiler_dir.to_string_lossy().to_string(),
    );
    if let Some(ref hx) = compiler.hx_app_root {
        envs.insert("HX_APP_ROOT".to_string(), hx.to_string_lossy().to_string());
    }

    let platform_arg = if is_vapor { "app" } else { "app-android" };
    on_log(
        "info",
        format!(
            "  使用{}无头编译 uni-app x ({}) 源码: {}",
            compiler.source_label,
            if is_vapor { "Vapor 蒸汽模式" } else { "VDOM 模式" },
            project_dir.display()
        ),
    );

    let mut cmd = new_hidden_command(&compiler.node_exe.to_string_lossy());
    cmd.args([
        compiler.uni_bin_js.to_string_lossy().as_ref(),
        "build",
        "-p",
        platform_arg,
    ])
    .current_dir(&compiler.compiler_dir)
    .envs(&envs)
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn()?;
    if let Some(out) = child.stdout.take() {
        let mut r = BufReader::new(out).lines();
        while let Ok(Some(line)) = r.next_line().await {
            if !line.trim().is_empty() {
                on_log("info", line);
            }
        }
    }
    if let Some(err) = child.stderr.take() {
        let mut r = BufReader::new(err).lines();
        while let Ok(Some(line)) = r.next_line().await {
            if !line.trim().is_empty() {
                on_log("warn", line);
            }
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::coded(
            "HEADLESS_UNIAPPX_BUILD_FAILED",
            format!("uni-app x 无头编译失败（退出码 {:?}）", status.code()),
            Some("请检查上方编译日志；也可以在 HBuilderX 中执行「发行 -> 原生App-本地打包 -> 生成本地打包App资源」后直接打包。".to_string()),
            None,
        ));
    }

    Ok(())
}
