use crate::models::settings::DcloudSdkProfile;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MiseToolStatus {
    pub name: String,
    pub version: String,
    pub status: String, // "installed" | "missing"
    pub used_by: String,
    pub install_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidComponentStatus {
    pub id: String,
    pub label: String,
    pub status: String, // "installed" | "missing"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefenderExclusionStatus {
    pub supported: bool,
    pub realtime_enabled: bool,
    pub excluded: bool,
    pub target_dir: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvStatusReport {
    pub mise_available: bool,
    pub mise_path: Option<String>,
    pub mise_version: String,
    pub mise_data_dir: String,
    pub mise_tools: Vec<MiseToolStatus>,
    pub android_sdk_dir: String,
    pub android_sdk_valid: bool,
    pub sdkmanager_path: Option<String>,
    pub android_components: Vec<AndroidComponentStatus>,
    pub hbuilderx_cli_valid: bool,
    pub dcloud_sdks_count: usize,
    pub uni_compiler_available: bool,
    pub uni_compiler_source: String,
    pub uni_compiler_path: Option<String>,
    #[serde(default)]
    pub defender_status: Option<DefenderExclusionStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DcloudSdkInspection {
    pub valid: bool,
    pub sdk_root: String,
    pub suggested_profile: DcloudSdkProfile,
    pub found_aars: Vec<String>,
    pub missing_base_aars: Vec<String>,
    pub has_assets_data: bool,
    pub has_integrate_template: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatusInfo {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub url: String,
    pub tools_count: usize,
}
