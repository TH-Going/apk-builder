use crate::core::{keytool, mise, resource_loader};
use crate::error::{AppError, AppResult};
use crate::models::project::{ManifestAndroidConfig, ProjectConfig, ScannedProjectDraft};
use crate::state::AppState;
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use crate::utils::process::{
    is_file_lock_io_error, kill_owned_gradle_kotlin_daemons_sync,
    parse_gradle_version_from_wrapper_props, remove_dir_all_with_detail, stop_gradle_daemons_sync,
};
use std::path::{Path, PathBuf};

fn project_json_path(state: &AppState, project_id: &str) -> PathBuf {
    state
        .get_settings()
        .projects_dir()
        .join(project_id)
        .join("project.json")
}

fn detect_project_kind_from_manifest(proj: &ProjectConfig) -> Option<String> {
    resource_loader::detect_project_kind_for_project(proj)
}

pub fn list_projects(state: &AppState) -> AppResult<Vec<ProjectConfig>> {
    let dir = state.get_settings().projects_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut list = Vec::new();
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let pjson = entry.path().join("project.json");
        if pjson.exists() {
            if let Ok(mut proj) = read_json_file::<ProjectConfig>(&pjson) {
                proj.signing.has_saved_secret = keytool::has_signing_secret(&proj.id);
                if let Some(detected) = detect_project_kind_from_manifest(&proj) {
                    proj.project_kind = detected;
                }
                list.push(proj);
            }
        }
    }
    list.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    Ok(list)
}

pub fn get_project(state: &AppState, project_id: &str) -> AppResult<ProjectConfig> {
    let pjson = project_json_path(state, project_id);
    if !pjson.exists() {
        return Err(AppError::not_found(format!("项目不存在: {project_id}")));
    }
    let mut proj: ProjectConfig = read_json_file(&pjson)?;
    proj.signing.has_saved_secret = keytool::has_signing_secret(&proj.id);
    if let Some(detected) = detect_project_kind_from_manifest(&proj) {
        proj.project_kind = detected;
    }
    Ok(proj)
}

pub fn save_project(state: &AppState, mut project: ProjectConfig) -> AppResult<ProjectConfig> {
    if project.id.trim().is_empty() {
        project.id = format!("proj-{}", uuid::Uuid::new_v4().simple());
    }
    project.signing.has_saved_secret = keytool::has_signing_secret(&project.id);
    let path = project_json_path(state, &project.id);

    // 若版本名或版本号较上次保存有改动，自动无损写回项目 manifest.json
    let version_changed = if path.exists() {
        read_json_file::<ProjectConfig>(&path)
            .map(|prev| {
                prev.version_name != project.version_name
                    || prev.version_code != project.version_code
            })
            .unwrap_or(false)
    } else {
        false
    };

    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    write_json_file(&path, &project)?;

    if version_changed {
        let _ = resource_loader::sync_version_to_manifest(&project);
    }

    state.emit_state_synced("projects", Some(project.id.clone()));
    Ok(project)
}

pub fn duplicate_project(state: &AppState, project_id: &str) -> AppResult<ProjectConfig> {
    let mut orig = get_project(state, project_id)?;
    orig.id = format!("proj-{}", uuid::Uuid::new_v4().simple());
    orig.display_name = format!("{} (副本)", orig.display_name);
    orig.signing.has_saved_secret = false;
    orig.last_build_at = None;
    orig.last_build_status = None;
    orig.last_apk_path = None;
    save_project(state, orig)
}

pub fn delete_project(state: &AppState, project_id: &str) -> AppResult<()> {
    if state.has_running_build_for_project(project_id) {
        return Err(AppError::coded(
            "WORKSPACE_IN_USE",
            "当前项目正在打包中，无法删除项目",
            Some("请先停止当前构建任务，再重试删除项目。".to_string()),
            None,
        ));
    }
    let dir = state.get_settings().projects_dir().join(project_id);
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    let ws = state.get_settings().workspaces_dir().join(project_id);
    if ws.exists() {
        let _ = clean_workspace_dir_safely(state, project_id, &ws);
    }
    keytool::invalidate_secret_cache(project_id);
    state.emit_state_synced("projects", Some(project_id.to_string()));
    Ok(())
}

pub fn scan_directory(dir_path: &str) -> AppResult<ScannedProjectDraft> {
    resource_loader::scan_project_directory(Path::new(dir_path))
}

pub fn inspect_project_resource(state: &AppState, project_id: &str) -> AppResult<ScannedProjectDraft> {
    let proj = get_project(state, project_id)?;
    let dir = match &proj.resource_source {
        crate::models::project::ResourceSource::ExportedDir { path } => path.clone(),
        crate::models::project::ResourceSource::HBuilderXProject { project_dir, .. } => {
            project_dir.clone()
        }
        crate::models::project::ResourceSource::CliViteProject { project_dir, .. } => {
            project_dir.clone()
        }
    };
    resource_loader::scan_project_directory(Path::new(&dir))
}

fn format_workspace_rel_path(ws: &Path, failed_path: &Path) -> String {
    failed_path
        .strip_prefix(ws)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| failed_path.to_string_lossy().to_string())
}

fn retry_remove_workspace_dir(
    ws: &Path,
    delays_ms: &[u64],
) -> Result<(), (PathBuf, std::io::Error)> {
    let mut last_err = None;
    for &ms in delays_ms {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        match remove_dir_all_with_detail(ws) {
            Ok(()) => return Ok(()),
            Err((p, e)) => last_err = Some((p, e)),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        (
            ws.to_path_buf(),
            std::io::Error::new(std::io::ErrorKind::Other, "目录清理重试失败"),
        )
    }))
}

/// 安全清理指定项目的工作区目录：遇文件锁时自动释放本工具残留的 Gradle/Kotlin Daemon 并带退避重试
fn clean_workspace_dir_safely(state: &AppState, project_id: &str, ws: &Path) -> AppResult<()> {
    if !ws.exists() {
        return Ok(());
    }
    if state.has_running_build_for_project(project_id) {
        return Err(AppError::coded(
            "WORKSPACE_IN_USE",
            "当前项目正在打包中，无法清理 Gradle 工作区缓存",
            Some("请先停止当前构建任务，再重试清理缓存。".to_string()),
            None,
        ));
    }

    let settings = state.get_settings();
    let preferred_gradle_ver = parse_gradle_version_from_wrapper_props(ws);
    let preferred_java = get_project(state, project_id).ok().and_then(|proj| {
        settings
            .dcloud_sdks
            .iter()
            .find(|s| s.id == proj.sdk_profile_id)
            .map(|s| s.required_java.clone())
    });

    let (mut failed_path, mut io_err) = match remove_dir_all_with_detail(ws) {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };

    if !is_file_lock_io_error(&io_err) {
        let rel_path = format_workspace_rel_path(ws, &failed_path);
        return Err(AppError::coded(
            "WORKSPACE_CLEAN_FAILED",
            format!("清理工作区缓存失败 ({rel_path}): {io_err}"),
            Some("请检查目录权限后重试。".to_string()),
            Some(io_err.to_string()),
        ));
    }

    if state.has_other_running_build(project_id) {
        let rel_path = format_workspace_rel_path(ws, &failed_path);
        return Err(AppError::coded(
            "WORKSPACE_IN_USE",
            "工作区文件正被共享 Gradle 守护进程占用，且当前有其他项目正在构建",
            Some("为避免中断其他构建任务，暂未停止共享守护进程。请等待其他构建完成后再重试清理。".to_string()),
            Some(format!("{rel_path}: {io_err}")),
        ));
    }

    // 阶段 1：优雅停止 Gradle Daemon 后退避重试
    let gradle_user_home = settings.gradle_user_home_dir();
    let java_home = mise::resolve_any_java_home_sync(&settings, preferred_java.as_deref());
    stop_gradle_daemons_sync(
        ws,
        &gradle_user_home,
        java_home.as_deref(),
        preferred_gradle_ver.as_deref(),
    );

    match retry_remove_workspace_dir(ws, &[250, 500, 800]) {
        Ok(()) => return Ok(()),
        Err((p, e)) => {
            failed_path = p;
            io_err = e;
        }
    }

    // 阶段 2：精准终止仍驻留在当前工具目录的 Gradle / Kotlin Daemon 后退避重试
    if is_file_lock_io_error(&io_err) && !state.has_running_build() {
        let _ = kill_owned_gradle_kotlin_daemons_sync(&gradle_user_home, Some(ws));
        match retry_remove_workspace_dir(ws, &[200, 400, 600, 800, 1000]) {
            Ok(()) => return Ok(()),
            Err((p, e)) => {
                failed_path = p;
                io_err = e;
            }
        }
    }

    // 阶段 3：仍无法删除（多为外部编辑器、终端或资源管理器占用），返回精准相对路径提示
    let rel_path = format_workspace_rel_path(ws, &failed_path);
    Err(AppError::coded(
        "WORKSPACE_LOCKED",
        format!("清理缓存失败，文件仍被其他进程占用: {rel_path}"),
        Some(
            "已自动尝试停止本工具的 Gradle/Kotlin 守护进程，该文件可能仍被编辑器、终端或资源管理器占用，请关闭相关窗口后重试。"
                .to_string(),
        ),
        Some(io_err.to_string()),
    ))
}

pub fn clean_workspace(state: &AppState, project_id: &str) -> AppResult<()> {
    let ws = state.get_settings().workspaces_dir().join(project_id);
    clean_workspace_dir_safely(state, project_id, &ws)
}

pub fn read_manifest(state: &AppState, project_id: &str) -> AppResult<ManifestAndroidConfig> {
    let proj = get_project(state, project_id)?;
    resource_loader::read_manifest_android(&proj)
}

pub fn write_manifest(
    state: &AppState,
    project_id: &str,
    manifest: ManifestAndroidConfig,
) -> AppResult<ProjectConfig> {
    let mut proj = get_project(state, project_id)?;
    let _ = resource_loader::write_manifest_android(&proj, &manifest)?;

    proj.app_name = manifest.app_name;
    proj.app_id = manifest.app_id;
    proj.version_name = manifest.version_name;
    proj.version_code = manifest.version_code;
    proj.min_sdk = manifest.min_sdk;
    proj.target_sdk = manifest.target_sdk;
    if !manifest.abi_filters.is_empty() {
        proj.abi_filters = manifest.abi_filters;
    }
    proj.ignore_runtime_version_mismatch = manifest.ignore_version;

    // 已直接写回 manifest.json，保存 project.json 即可
    proj.signing.has_saved_secret = keytool::has_signing_secret(&proj.id);
    let path = project_json_path(state, &proj.id);
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    write_json_file(&path, &proj)?;
    state.emit_state_synced("projects", Some(proj.id.clone()));
    Ok(proj)
}

pub fn relocate_directory(
    state: &AppState,
    project_id: &str,
    dir_path: &str,
) -> AppResult<ProjectConfig> {
    let mut proj = get_project(state, project_id)?;
    let draft = resource_loader::scan_project_directory(Path::new(dir_path))?;
    proj.resource_source = draft.resource_source;
    proj.project_kind = draft.project_kind;
    if !draft.uts_detected.is_empty() {
        proj.uts.detected_modules = draft.uts_detected;
    }
    save_project(state, proj)
}
