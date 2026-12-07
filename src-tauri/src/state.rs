use crate::models::build::{BuildLogEntry, BuildStatusSnapshot};
use crate::models::settings::GlobalSettings;
use crate::utils::paths::{read_json_file, settings_file_path, write_json_file};
use crate::utils::process::kill_process_tree_sync;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// 单次构建任务在内存中保留的最大日志行数（超出后头部淘汰，全量日志同步落盘至 last-build.log）
pub const MAX_IN_MEMORY_LOG_LINES: usize = 10_000;
/// 内存中保留的已完成构建历史任务数上限（运行中任务永不淘汰）
const MAX_FINISHED_BUILDS_IN_MEMORY: usize = 6;

pub struct ActiveBuildTask {
    pub snapshot: BuildStatusSnapshot,
    pub logs: VecDeque<BuildLogEntry>,
    pub cancel_token: CancellationToken,
    pub child_pid: Arc<Mutex<Option<u32>>>,
    pub created_at_ms: u64,
}

pub struct McpServerHandle {
    pub port: u16,
    pub shutdown_tx: Option<oneshot::Sender<()>>,
}

#[derive(Clone)]
pub struct AppState {
    pub app_handle: AppHandle,
    pub resource_dir: PathBuf,
    pub settings: Arc<Mutex<GlobalSettings>>,
    pub builds: Arc<Mutex<HashMap<String, ActiveBuildTask>>>,
    pub latest_build_id: Arc<Mutex<Option<String>>>,
    pub mcp_handle: Arc<Mutex<Option<McpServerHandle>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSyncPayload {
    pub scope: String,
    pub entity_id: Option<String>,
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl AppState {
    pub fn new(app_handle: AppHandle, resource_dir: PathBuf) -> Self {
        let settings_path = settings_file_path();
        let settings = if settings_path.exists() {
            read_json_file::<GlobalSettings>(&settings_path).unwrap_or_default()
        } else {
            let def = GlobalSettings::default();
            let _ = write_json_file(&settings_path, &def);
            def
        };

        Self {
            app_handle,
            resource_dir,
            settings: Arc::new(Mutex::new(settings)),
            builds: Arc::new(Mutex::new(HashMap::new())),
            latest_build_id: Arc::new(Mutex::new(None)),
            mcp_handle: Arc::new(Mutex::new(None)),
        }
    }

    pub fn get_settings(&self) -> GlobalSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn save_settings(
        &self,
        new_settings: GlobalSettings,
    ) -> crate::error::AppResult<GlobalSettings> {
        let old_hx = self.settings.lock().unwrap().hbuilderx_cli_path.clone();
        write_json_file(&settings_file_path(), &new_settings)?;
        if old_hx != new_settings.hbuilderx_cli_path {
            crate::core::uni_compiler::invalidate_hbuilderx_cache();
        }
        *self.settings.lock().unwrap() = new_settings.clone();
        self.emit_state_synced("settings", None);
        Ok(new_settings)
    }

    pub fn emit_state_synced(&self, scope: &str, entity_id: Option<String>) {
        let _ = self.app_handle.emit(
            "app:state-synced",
            StateSyncPayload {
                scope: scope.to_string(),
                entity_id,
            },
        );
    }

    pub fn is_mcp_running(&self) -> (bool, u16) {
        let guard = self.mcp_handle.lock().unwrap();
        if let Some(h) = guard.as_ref() {
            (true, h.port)
        } else {
            (false, self.get_settings().mcp.port)
        }
    }

    /// 清理超出上限的已完成构建任务，防止长期运行导致日志常驻内存泄漏
    pub fn prune_finished_builds(&self) {
        let mut guard = self.builds.lock().unwrap();
        let mut finished: Vec<(String, u64)> = guard
            .iter()
            .filter(|(_, t)| t.snapshot.status != "running")
            .map(|(id, t)| (id.clone(), t.created_at_ms))
            .collect();
        if finished.len() <= MAX_FINISHED_BUILDS_IN_MEMORY {
            return;
        }
        // 按时间倒序保留最新 N 个，淘汰更早的已完成任务
        finished.sort_by(|a, b| b.1.cmp(&a.1));
        for (old_id, _) in finished.into_iter().skip(MAX_FINISHED_BUILDS_IN_MEMORY) {
            guard.remove(&old_id);
        }
    }

    /// 是否存在正在进行的构建任务
    pub fn has_running_build(&self) -> bool {
        self.builds
            .lock()
            .unwrap()
            .values()
            .any(|t| t.snapshot.status == "running")
    }

    /// 指定项目是否存在正在进行的构建任务
    pub fn has_running_build_for_project(&self, project_id: &str) -> bool {
        self.builds
            .lock()
            .unwrap()
            .values()
            .any(|t| t.snapshot.status == "running" && t.snapshot.project_id == project_id)
    }

    /// 除指定项目外是否存在其他正在进行的构建任务
    pub fn has_other_running_build(&self, project_id: &str) -> bool {
        self.builds
            .lock()
            .unwrap()
            .values()
            .any(|t| t.snapshot.status == "running" && t.snapshot.project_id != project_id)
    }

    /// 同步中止全部运行中的构建任务并清理子进程树（托盘退出时调用，防止孤儿进程锁目录）
    pub fn cancel_all_active_builds_sync(&self) {
        let pids: Vec<u32> = {
            let guard = self.builds.lock().unwrap();
            let mut list = Vec::new();
            for task in guard.values() {
                if task.snapshot.status == "running" {
                    task.cancel_token.cancel();
                    if let Some(pid) = *task.child_pid.lock().unwrap() {
                        list.push(pid);
                    }
                }
            }
            list
        };
        for pid in pids {
            kill_process_tree_sync(pid);
        }
    }

    /// 彻底退出应用时的同步清理：中止运行中构建，并精准结束本工具托管的常驻 Gradle / Kotlin Daemon
    pub fn cleanup_background_processes_sync(&self) {
        self.cancel_all_active_builds_sync();
        let gradle_home = self.get_settings().gradle_user_home_dir();
        let _ = crate::utils::process::kill_owned_gradle_kotlin_daemons_sync(&gradle_home, None);
    }
}
