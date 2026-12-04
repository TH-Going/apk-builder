use crate::models::build::{BuildLogEntry, BuildStatusSnapshot};
use crate::models::settings::GlobalSettings;
use crate::utils::paths::{read_json_file, settings_file_path, write_json_file};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub struct ActiveBuildTask {
    pub snapshot: BuildStatusSnapshot,
    pub logs: Vec<BuildLogEntry>,
    pub cancel_token: CancellationToken,
    pub child_pid: Arc<Mutex<Option<u32>>>,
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

    pub fn save_settings(&self, new_settings: GlobalSettings) -> crate::error::AppResult<GlobalSettings> {
        write_json_file(&settings_file_path(), &new_settings)?;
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
}
