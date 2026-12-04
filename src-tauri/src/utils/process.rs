use std::collections::HashMap;
use std::path::Path;
use tokio::process::Command;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 构建不弹黑窗的异步子进程 Command
pub fn new_hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 构建带目录与环境变量的 Command
pub fn build_command(
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    envs: Option<&HashMap<String, String>>,
) -> Command {
    let mut cmd = new_hidden_command(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    if let Some(env_map) = envs {
        cmd.envs(env_map);
    }
    cmd
}

/// 在 Windows 上彻底清理进程树（避免 Gradle / Java 子进程残留锁住 build 目录）
pub async fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = new_hidden_command("taskkill");
        cmd.args(["/F", "/T", "/PID", &pid.to_string()]);
        let _ = cmd.output().await;
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("kill");
        cmd.args(["-9", &pid.to_string()]);
        let _ = cmd.output().await;
    }
}

/// 用 Windows 资源管理器打开目录并高亮选中文件
pub fn reveal_in_explorer(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("explorer.exe");
        let target = path.to_string_lossy().replace('/', "\\");
        if path.is_file() {
            cmd.arg(format!("/select,{target}"));
        } else {
            cmd.arg(target);
        }
        cmd.spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}
