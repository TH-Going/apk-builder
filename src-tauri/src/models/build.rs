use serde::{Deserialize, Serialize};

fn default_ok_level() -> String {
    "ok".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightCheckItem {
    pub key: String,
    pub title: String,
    pub ok: bool,
    /// "ok" | "warning" | "error"（warning 项可忽略、不阻塞构建，但需要提醒并给出处理建议）
    #[serde(default = "default_ok_level")]
    pub level: String,
    pub detail: String,
    #[serde(default)]
    pub suggestion: Option<String>,
    pub tab: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub passed: bool,
    #[serde(default)]
    pub has_warnings: bool,
    pub items: Vec<PreflightCheckItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildLogEntry {
    pub ts: String,
    pub level: String, // "info" | "stage" | "success" | "warn" | "error"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildDiagnosis {
    pub title: String,
    pub reason: String,
    pub suggestion: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildArtifactResult {
    pub file_name: String,
    pub full_path: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub version: String,
    pub build_type: String,
    pub duration_ms: u64,
    pub finished_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildStatusSnapshot {
    pub build_id: String,
    pub project_id: String,
    pub project_name: String,
    pub status: String, // "idle" | "running" | "success" | "failed" | "cancelled"
    pub stage_index: i32,
    pub stage_name: String,
    pub progress: u8,
    pub result_apk: Option<BuildArtifactResult>,
    pub diagnosis: Option<BuildDiagnosis>,
    pub total_log_lines: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_source: Option<String>, // "ui" | "mcp"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildHistoryItem {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub version: String,
    pub build_type: String,
    pub status: String,
    pub duration: String,
    pub size: String,
    pub time: String,
    pub apk_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteHistoryResult {
    pub deleted_records: usize,
    pub deleted_files: usize,
    pub missing_files: usize,
    pub failed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildLogsPage {
    pub build_id: String,
    pub offset: usize,
    pub total: usize,
    pub entries: Vec<BuildLogEntry>,
}
