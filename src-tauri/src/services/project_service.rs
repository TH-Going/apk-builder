use crate::core::{keytool, resource_loader};
use crate::error::{AppError, AppResult};
use crate::models::project::{ManifestAndroidConfig, ProjectConfig, ScannedProjectDraft};
use crate::state::AppState;
use crate::utils::paths::{ensure_dir, read_json_file, write_json_file};
use std::path::{Path, PathBuf};

fn project_json_path(state: &AppState, project_id: &str) -> PathBuf {
    state
        .get_settings()
        .projects_dir()
        .join(project_id)
        .join("project.json")
}

fn detect_project_kind_from_manifest(proj: &ProjectConfig) -> Option<String> {
    let mpath = resource_loader::resolve_project_manifest_path(proj)?;
    let raw = std::fs::read_to_string(&mpath).ok()?;
    let val = crate::utils::paths::parse_jsonc_str(&raw).ok()?;
    if val.get("uni-app-x").is_some() {
        Some("uniappx".to_string())
    } else {
        None
    }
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
                if proj.project_kind == "uniapp" {
                    if let Some(detected) = detect_project_kind_from_manifest(&proj) {
                        proj.project_kind = detected;
                    }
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
    if proj.project_kind == "uniapp" {
        if let Some(detected) = detect_project_kind_from_manifest(&proj) {
            proj.project_kind = detected;
        }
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
    let dir = state.get_settings().projects_dir().join(project_id);
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    let ws = state.get_settings().workspaces_dir().join(project_id);
    if ws.exists() {
        let _ = std::fs::remove_dir_all(ws);
    }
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

pub fn clean_workspace(state: &AppState, project_id: &str) -> AppResult<()> {
    let ws = state.get_settings().workspaces_dir().join(project_id);
    if ws.exists() {
        std::fs::remove_dir_all(&ws)?;
    }
    Ok(())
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
    if !draft.uts_detected.is_empty() {
        proj.uts.detected_modules = draft.uts_detected;
    }
    save_project(state, proj)
}
