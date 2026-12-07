use crate::error::{AppError, AppResult};
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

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

/// 在 Windows 上彻底清理进程树（避免 Gradle / Java / Node 子进程残留锁住 build 目录）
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

/// 同步清理进程树（用于系统托盘退出回调等无法 await 的场景）
pub fn kill_process_tree_sync(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("taskkill");
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.args(["/F", "/T", "/PID", &pid.to_string()]);
        let _ = cmd.output();
    }
    #[cfg(not(windows))]
    {
        let mut cmd = std::process::Command::new("kill");
        cmd.args(["-9", &pid.to_string()]);
        let _ = cmd.output();
    }
}

/// 通用异步防死锁流式命令执行器：
/// - 通过 `tokio::select!` 并发消费 `stdout` 与 `stderr`，彻底杜绝 Windows 4KB 管道死锁；
/// - 通过 `read_until(b'\n')` + 容错解码，彻底杜绝 GBK 中文输出触发 UTF-8 截断中断；
/// - 可选接入 `CancellationToken` 与 `child_pid_slot`，实现任意阶段秒级中止并清理整棵进程树。
pub async fn run_streaming_command<F>(
    mut cmd: Command,
    stdin_payload: Option<&[u8]>,
    cancel_token: Option<&CancellationToken>,
    child_pid_slot: Option<&Arc<Mutex<Option<u32>>>>,
    mut on_line: F,
) -> AppResult<ExitStatus>
where
    F: FnMut(bool, String) + Send,
{
    if stdin_payload.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    if let Some(tok) = cancel_token {
        if tok.is_cancelled() {
            return Err(AppError::coded("BUILD_CANCELLED", "构建已被用户中止", None, None));
        }
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();
    if let Some(slot) = child_pid_slot {
        *slot.lock().unwrap() = pid;
    }

    if let Some(payload) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload).await;
            let _ = stdin.shutdown().await;
        }
    }

    let mut out_reader = child.stdout.take().map(BufReader::new);
    let mut err_reader = child.stderr.take().map(BufReader::new);
    let mut out_buf: Vec<u8> = Vec::with_capacity(512);
    let mut err_buf: Vec<u8> = Vec::with_capacity(512);

    let decode_line = |buf: &mut Vec<u8>| -> String {
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        let text = decode_console_bytes(buf);
        buf.clear();
        text
    };

    loop {
        if out_reader.is_none() && err_reader.is_none() {
            break;
        }

        tokio::select! {
            _ = async {
                match cancel_token {
                    Some(tok) => tok.cancelled().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(p) = pid {
                    kill_process_tree(p).await;
                }
                if let Some(slot) = child_pid_slot {
                    *slot.lock().unwrap() = None;
                }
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
                        on_line(false, decode_line(&mut out_buf));
                    }
                    _ => {
                        out_reader = None;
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
                        on_line(true, decode_line(&mut err_buf));
                    }
                    _ => {
                        err_reader = None;
                    }
                }
            }
        }
    }

    let status = child.wait().await?;
    if let Some(slot) = child_pid_slot {
        *slot.lock().unwrap() = None;
    }
    Ok(status)
}

/// 优先按 UTF-8 解码；在 Windows 中文控制台输出非 UTF-8（如 GBK/CP936）时调用系统 ANSI 代码页无损转 UTF-8
pub fn decode_console_bytes(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                dw_flags: u32,
                lp_multi_byte_str: *const u8,
                cb_multi_byte: i32,
                lp_wide_char_str: *mut u16,
                cch_wide_char: i32,
            ) -> i32;
        }
        const CP_ACP: u32 = 0;
        if !bytes.is_empty() && bytes.len() <= i32::MAX as usize {
            let needed = unsafe {
                MultiByteToWideChar(
                    CP_ACP,
                    0,
                    bytes.as_ptr(),
                    bytes.len() as i32,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if needed > 0 {
                let mut wide = vec![0u16; needed as usize];
                let written = unsafe {
                    MultiByteToWideChar(
                        CP_ACP,
                        0,
                        bytes.as_ptr(),
                        bytes.len() as i32,
                        wide.as_mut_ptr(),
                        needed,
                    )
                };
                if written > 0 {
                    return String::from_utf16_lossy(&wide[..written as usize]);
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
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
