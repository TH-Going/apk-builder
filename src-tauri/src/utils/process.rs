use crate::error::{AppError, AppResult};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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

fn normalize_win_path_str(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\").to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

/// 从工作区的 `gradle/wrapper/gradle-wrapper.properties` 中解析 Gradle 版本号
pub fn parse_gradle_version_from_wrapper_props(workspace_dir: &Path) -> Option<String> {
    let props_path = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.properties");
    let content = std::fs::read_to_string(&props_path).ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || !trimmed.starts_with("distributionUrl=") {
            continue;
        }
        let url_part = trimmed.trim_start_matches("distributionUrl=");
        if let Some(pos) = url_part.rfind("gradle-") {
            let after = &url_part[pos + "gradle-".len()..];
            for suffix in ["-bin.zip", "-all.zip"] {
                if let Some(end) = after.find(suffix) {
                    let ver = after[..end].trim();
                    if !ver.is_empty() {
                        return Some(ver.to_string());
                    }
                }
            }
        }
    }
    None
}

/// 在 `GRADLE_USER_HOME/wrapper/dists` 中查找已缓存的 `gradle.bat`（或非 Windows 下的 `gradle`）
pub fn find_cached_gradle_bat(
    gradle_user_home: &Path,
    preferred_version: Option<&str>,
) -> Option<PathBuf> {
    let dists_dir = gradle_user_home.join("wrapper").join("dists");
    if !dists_dir.exists() {
        return None;
    }

    let bin_name = if cfg!(windows) { "gradle.bat" } else { "gradle" };
    let pref = preferred_version.map(str::trim).filter(|s| !s.is_empty());
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();

    if let Ok(dist_entries) = std::fs::read_dir(&dists_dir) {
        for dist_entry in dist_entries.flatten() {
            let dist_path = dist_entry.path();
            if !dist_path.is_dir() {
                continue;
            }
            let dist_name = dist_entry.file_name().to_string_lossy().to_string();
            if let Ok(hash_entries) = std::fs::read_dir(&dist_path) {
                for hash_entry in hash_entries.flatten() {
                    let hash_path = hash_entry.path();
                    if !hash_path.is_dir() {
                        continue;
                    }
                    if let Ok(inner_entries) = std::fs::read_dir(&hash_path) {
                        for inner in inner_entries.flatten() {
                            let inner_path = inner.path();
                            if !inner_path.is_dir() {
                                continue;
                            }
                            let exe = inner_path.join("bin").join(bin_name);
                            if exe.is_file() {
                                candidates.push((dist_name.clone(), exe));
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(ver) = pref {
        let prefix = format!("gradle-{ver}-");
        if let Some((_, matched)) = candidates
            .iter()
            .filter(|(name, _)| name.starts_with(&prefix) || name == &format!("gradle-{ver}"))
            .max_by(|a, b| a.1.cmp(&b.1))
        {
            return Some(matched.clone());
        }
    }

    candidates
        .into_iter()
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, p)| p)
}

fn build_daemon_stop_env(
    gradle_user_home: &Path,
    java_home: Option<&Path>,
) -> Vec<(String, String)> {
    let mut env_map: HashMap<String, String> = std::env::vars().collect();
    let set_ci = |map: &mut HashMap<String, String>, key: &str, val: String| {
        if let Some(existing) = map.keys().find(|k| k.eq_ignore_ascii_case(key)).cloned() {
            map.remove(&existing);
        }
        map.insert(key.to_string(), val);
    };

    set_ci(
        &mut env_map,
        "GRADLE_USER_HOME",
        gradle_user_home.to_string_lossy().to_string(),
    );

    if let Some(jh) = java_home {
        set_ci(&mut env_map, "JAVA_HOME", jh.to_string_lossy().to_string());
        let existing_path = env_map
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let mut paths = vec![jh.join("bin")];
        paths.extend(std::env::split_paths(&existing_path));
        if let Ok(joined) = std::env::join_paths(paths) {
            set_ci(&mut env_map, "PATH", joined.to_string_lossy().to_string());
        }
    }

    env_map.into_iter().collect()
}

/// 优雅停止指定 `GRADLE_USER_HOME` 关联的 Gradle Daemon（带超时与防管道死锁保护）
pub fn stop_gradle_daemons_sync(
    workspace_dir: &Path,
    gradle_user_home: &Path,
    java_home: Option<&Path>,
    preferred_gradle_version: Option<&str>,
) {
    let cached_bat = find_cached_gradle_bat(gradle_user_home, preferred_gradle_version);
    let (script_path, work_dir) = if let Some(bat) = cached_bat {
        (bat, gradle_user_home.to_path_buf())
    } else {
        let wrapper_bat = workspace_dir.join(if cfg!(windows) {
            "gradlew.bat"
        } else {
            "gradlew"
        });
        let wrapper_jar = workspace_dir
            .join("gradle")
            .join("wrapper")
            .join("gradle-wrapper.jar");
        if !wrapper_bat.exists() || !wrapper_jar.exists() {
            return;
        }
        (wrapper_bat, workspace_dir.to_path_buf())
    };

    if !work_dir.exists() {
        return;
    }

    let envs = build_daemon_stop_env(gradle_user_home, java_home);
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd.exe");
        c.arg("/C").arg(&script_path).arg("--stop");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    } else {
        let mut c = std::process::Command::new(&script_path);
        c.arg("--stop");
        c
    };

    cmd.current_dir(&work_dir)
        .env_clear()
        .envs(envs)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    if let Ok(mut child) = cmd.spawn() {
        let pid = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        kill_process_tree_sync(pid);
                        let _ = child.wait();
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
    }
}

/// 判定命令行是否属于本工具托管的 Gradle Daemon 或 Kotlin Compile Daemon（绝不误杀外部进程）
pub fn is_owned_gradle_or_kotlin_daemon_cmd(
    cmd_line: &str,
    gradle_user_home: &Path,
    workspace_dir: Option<&Path>,
) -> bool {
    let cmd_norm = cmd_line.replace('/', "\\").to_ascii_lowercase();
    let is_gradle_daemon = cmd_norm.contains("org.gradle.launcher.daemon.bootstrap.gradledaemon");
    let is_kotlin_daemon = cmd_norm.contains("org.jetbrains.kotlin.daemon.kotlincompiledaemon");
    let is_daemon = is_gradle_daemon || is_kotlin_daemon;

    let gradle_home_norm = normalize_win_path_str(&gradle_user_home.to_string_lossy());
    if !gradle_home_norm.is_empty() && cmd_norm.contains(&gradle_home_norm) && is_daemon {
        return true;
    }

    if let Some(ws) = workspace_dir {
        let ws_norm = normalize_win_path_str(&ws.to_string_lossy());
        if !ws_norm.is_empty()
            && cmd_norm.contains(&ws_norm)
            && (is_daemon || cmd_norm.contains("gradle") || cmd_norm.contains("kotlin"))
        {
            return true;
        }
    }

    false
}

/// 精准终止仍在本工具 `GRADLE_USER_HOME` 或工作区下驻留的 Gradle / Kotlin Daemon 进程
pub fn kill_owned_gradle_kotlin_daemons_sync(
    gradle_user_home: &Path,
    workspace_dir: Option<&Path>,
) -> usize {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ps_script = r#"Get-CimInstance Win32_Process -Filter "Name='java.exe' OR Name='javaw.exe'" | ForEach-Object { if ($_.CommandLine) { "$($_.ProcessId)`t$($_.CommandLine)" } }"#;
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
            .stdin(std::process::Stdio::null());

        let Ok(out) = cmd.output() else {
            return 0;
        };
        let text = decode_console_bytes(&out.stdout);
        let mut killed = 0usize;
        for line in text.lines() {
            if let Some((pid_str, cmd_line)) = line.split_once('\t') {
                if let Ok(pid) = pid_str.trim().parse::<u32>() {
                    if is_owned_gradle_or_kotlin_daemon_cmd(
                        cmd_line,
                        gradle_user_home,
                        workspace_dir,
                    ) {
                        kill_process_tree_sync(pid);
                        killed += 1;
                    }
                }
            }
        }
        killed
    }
    #[cfg(not(windows))]
    {
        let _ = (gradle_user_home, workspace_dir);
        0
    }
}

/// 判断是否为 Windows/通用文件占用或权限锁定导致的 IO 错误
pub fn is_file_lock_io_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(windows)]
    {
        // 32: ERROR_SHARING_VIOLATION, 33: ERROR_LOCK_VIOLATION,
        // 5: ERROR_ACCESS_DENIED, 145: ERROR_DIR_NOT_EMPTY
        if matches!(err.raw_os_error(), Some(32 | 33 | 5 | 145)) {
            return true;
        }
    }
    false
}

fn clear_readonly_if_needed(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

fn remove_file_clearing_readonly(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            clear_readonly_if_needed(path);
            std::fs::remove_file(path)
        }
        Err(e) => Err(e),
    }
}

fn remove_dir_clearing_readonly(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            clear_readonly_if_needed(path);
            std::fs::remove_dir(path)
        }
        Err(e) => Err(e),
    }
}

fn remove_entry_recursive(
    path: &Path,
    first_err: &mut Option<(PathBuf, std::io::Error)>,
) -> bool {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(e) => {
            if first_err.is_none() {
                *first_err = Some((path.to_path_buf(), e));
            }
            return false;
        }
    };

    if meta.file_type().is_symlink() {
        let res = std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path));
        if let Err(e) = res {
            if e.kind() != std::io::ErrorKind::NotFound {
                if first_err.is_none() {
                    *first_err = Some((path.to_path_buf(), e));
                }
                return false;
            }
        }
        return true;
    }

    if meta.is_dir() {
        let entries = match std::fs::read_dir(path) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(e) => {
                if first_err.is_none() {
                    *first_err = Some((path.to_path_buf(), e));
                }
                return false;
            }
        };

        let mut all_children_removed = true;
        for entry_res in entries {
            match entry_res {
                Ok(entry) => {
                    if !remove_entry_recursive(&entry.path(), first_err) {
                        all_children_removed = false;
                    }
                }
                Err(e) => {
                    all_children_removed = false;
                    if first_err.is_none() {
                        *first_err = Some((path.to_path_buf(), e));
                    }
                }
            }
        }

        if all_children_removed {
            if let Err(e) = remove_dir_clearing_readonly(path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    if first_err.is_none() {
                        *first_err = Some((path.to_path_buf(), e));
                    }
                    return false;
                }
            }
            return true;
        }
        return false;
    }

    if let Err(e) = remove_file_clearing_readonly(path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            if first_err.is_none() {
                *first_err = Some((path.to_path_buf(), e));
            }
            return false;
        }
    }
    true
}

/// 递归删除目录（自动清除只读属性，并在部分文件被占时尽量清理其余文件且精确返回首个锁定文件路径）
pub fn remove_dir_all_with_detail(root: &Path) -> Result<(), (PathBuf, std::io::Error)> {
    match std::fs::symlink_metadata(root) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err((root.to_path_buf(), e)),
    }

    let mut first_err: Option<(PathBuf, std::io::Error)> = None;
    let _ = remove_entry_recursive(root, &mut first_err);
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_gradle_version_from_wrapper_props() {
        let dir = std::env::temp_dir().join(format!("apk_proc_test_1_{}", uuid::Uuid::new_v4()));
        assert_eq!(parse_gradle_version_from_wrapper_props(&dir), None);

        let wrapper_dir = dir.join("gradle").join("wrapper");
        std::fs::create_dir_all(&wrapper_dir).unwrap();
        let props = wrapper_dir.join("gradle-wrapper.properties");

        std::fs::write(
            &props,
            "distributionBase=GRADLE_USER_HOME\ndistributionUrl=https\\://mirrors.cloud.tencent.com/gradle/gradle-8.14.3-bin.zip\n",
        )
        .unwrap();
        assert_eq!(
            parse_gradle_version_from_wrapper_props(&dir).as_deref(),
            Some("8.14.3")
        );

        std::fs::write(
            &props,
            "# comment\ndistributionUrl=https\\://services.gradle.org/distributions/gradle-9.2.1-all.zip\n",
        )
        .unwrap();
        assert_eq!(
            parse_gradle_version_from_wrapper_props(&dir).as_deref(),
            Some("9.2.1")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_is_owned_gradle_or_kotlin_daemon_cmd() {
        let gradle_home = Path::new(r"D:\AndroidBundlerData\runtime\gradle-home\");
        let ws = Path::new(r"D:\AndroidBundlerData\workspaces\proj-abc");

        let gradle_daemon_cmd = r#"D:\AndroidBundlerData\runtime\mise\data\installs\java\temurin-17\bin\java.exe -Xmx4096m -cp D:/AndroidBundlerData/runtime/gradle-home/wrapper/dists/gradle-8.14.3-bin/xyz/gradle-8.14.3/lib/gradle-daemon-main-8.14.3.jar org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.14.3"#;
        assert!(is_owned_gradle_or_kotlin_daemon_cmd(
            gradle_daemon_cmd,
            gradle_home,
            Some(ws)
        ));

        let kotlin_daemon_cmd = r#"D:\AndroidBundlerData\runtime\mise\data\installs\java\temurin-17\bin\java -cp D:\AndroidBundlerData\runtime\gradle-home\caches\modules-2\files-2.1\org.jetbrains.kotlin\kotlin-daemon-embeddable\2.2.0\kotlin-daemon-embeddable-2.2.0.jar org.jetbrains.kotlin.daemon.KotlinCompileDaemon"#;
        assert!(is_owned_gradle_or_kotlin_daemon_cmd(
            kotlin_daemon_cmd,
            gradle_home,
            Some(ws)
        ));

        let ws_only_cmd = r#"java.exe -Duser.dir=d:\androidbundlerdata\workspaces\proj-abc org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.14.3"#;
        assert!(is_owned_gradle_or_kotlin_daemon_cmd(
            ws_only_cmd,
            gradle_home,
            Some(ws)
        ));

        let external_gradle_cmd = r#"C:\Program Files\Java\jdk-17\bin\java.exe -cp C:\Users\Admin\.gradle\wrapper\dists\gradle-8.10\gradle-daemon-main.jar org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10"#;
        assert!(!is_owned_gradle_or_kotlin_daemon_cmd(
            external_gradle_cmd,
            gradle_home,
            Some(ws)
        ));

        let unrelated_java = r#"C:\Program Files\Java\jdk-17\bin\java.exe -jar idea.jar"#;
        assert!(!is_owned_gradle_or_kotlin_daemon_cmd(
            unrelated_java,
            gradle_home,
            Some(ws)
        ));
    }

    #[test]
    fn test_remove_dir_all_with_detail_handles_nested_and_readonly() {
        let dir = std::env::temp_dir().join(format!("apk_proc_test_2_{}", uuid::Uuid::new_v4()));
        let nested = dir.join("app").join("build");
        std::fs::create_dir_all(&nested).unwrap();
        let ro_file = nested.join("classes3.dex");
        std::fs::write(&ro_file, b"dex").unwrap();
        let mut perms = std::fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&ro_file, perms).unwrap();

        remove_dir_all_with_detail(&dir).unwrap();
        assert!(!dir.exists());
        // 对不存在的目录再次调用应幂等返回 Ok
        remove_dir_all_with_detail(&dir).unwrap();
    }
}
