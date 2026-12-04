use crate::models::signing::SigningMetadata;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ResourceSource {
    ExportedDir {
        path: String,
    },
    HBuilderXProject {
        #[serde(rename = "projectDir")]
        project_dir: String,
        #[serde(rename = "projectName")]
        project_name: String,
    },
    CliViteProject {
        #[serde(rename = "projectDir")]
        project_dir: String,
        #[serde(rename = "packageManager")]
        package_manager: String,
        #[serde(rename = "buildScript")]
        build_script: String,
        #[serde(rename = "nodeVersion")]
        node_version: Option<String>,
        #[serde(rename = "distRelativePath")]
        dist_relative_path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IconConfig {
    #[serde(default)]
    pub icon_path: String,
    #[serde(default)]
    pub push_path: String,
    #[serde(default)]
    pub splash_path: String,
    #[serde(default)]
    pub splash_is_nine_patch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EnabledRecipeState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub params: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UtsConfig {
    #[serde(default = "default_uts_mode")]
    pub mode: String, // "auto" | "force" | "disable"
    #[serde(default)]
    pub detected_modules: Vec<String>,
}

fn default_uts_mode() -> String {
    "auto".to_string()
}

impl Default for UtsConfig {
    fn default() -> Self {
        Self {
            mode: "auto".to_string(),
            detected_modules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativePluginItem {
    pub id: String,
    pub name: String,
    pub aar_path: String,
    pub class_name: String,
    #[serde(rename = "type")]
    pub plugin_type: String, // "module" | "component"
    #[serde(default)]
    pub hooks_class: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    pub id: String,
    pub display_name: String,
    pub sdk_profile_id: String,
    /// 工程引擎类型："uniapp" | "uniappx_vapor" | "uniappx_vdom"（兼容历史 "uniappx"）
    #[serde(default = "default_project_kind")]
    pub project_kind: String,

    pub app_id: String,
    pub app_name: String,
    pub application_id: String,
    #[serde(default)]
    pub dcloud_appkey: String,
    pub version_name: String,
    pub version_code: u32,
    #[serde(default)]
    pub auto_increment_version_code: bool,

    #[serde(default = "default_min_sdk")]
    pub min_sdk: u32,
    #[serde(default = "default_target_sdk")]
    pub target_sdk: u32,
    #[serde(default = "default_compile_sdk")]
    pub compile_sdk: u32,
    #[serde(default = "default_abi_filters")]
    pub abi_filters: Vec<String>,
    #[serde(default = "default_dark_mode")]
    pub dark_mode: String, // "light" | "dark" | "auto"
    #[serde(default = "default_build_type")]
    pub build_type: String, // "release" | "debug" | "custom_base"
    #[serde(default)]
    pub google_play_compliant: bool,
    #[serde(default)]
    pub minify_enabled: bool,
    /// 打包时自动向工作区产物 www/manifest.json 注入 compatible.ignoreVersion = true（消除手机端版本不匹配弹窗）
    #[serde(default)]
    pub ignore_runtime_version_mismatch: bool,

    pub resource_source: ResourceSource,
    #[serde(default)]
    pub icons: IconConfig,
    #[serde(default)]
    pub enabled_recipes: HashMap<String, EnabledRecipeState>,
    #[serde(default)]
    pub uts: UtsConfig,
    #[serde(default)]
    pub native_plugins: Vec<NativePluginItem>,
    #[serde(default)]
    pub signing: SigningMetadata,
    pub output_dir_override: Option<String>,

    #[serde(default)]
    pub last_build_at: Option<String>,
    #[serde(default)]
    pub last_build_status: Option<String>,
    #[serde(default)]
    pub last_apk_path: Option<String>,
}

fn default_true() -> bool {
    true
}
fn default_project_kind() -> String {
    "uniapp".to_string()
}
fn default_min_sdk() -> u32 {
    21
}
fn default_target_sdk() -> u32 {
    34
}
fn default_compile_sdk() -> u32 {
    36
}
fn default_abi_filters() -> Vec<String> {
    vec!["armeabi-v7a".to_string(), "arm64-v8a".to_string()]
}
fn default_dark_mode() -> String {
    "light".to_string()
}
fn default_build_type() -> String {
    "release".to_string()
}
fn default_screen_orientation() -> String {
    "portrait-primary".to_string()
}
fn default_privacy_prompt() -> String {
    "template".to_string()
}

/// manifest.json 中与 Android App 强相关的可视化配置视图
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAndroidConfig {
    pub manifest_path: Option<String>,
    pub app_name: String,
    pub app_id: String,
    pub version_name: String,
    pub version_code: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_min_sdk")]
    pub min_sdk: u32,
    #[serde(default = "default_target_sdk")]
    pub target_sdk: u32,
    #[serde(default = "default_abi_filters")]
    pub abi_filters: Vec<String>,
    #[serde(default)]
    pub schemes: String,
    #[serde(default = "default_screen_orientation")]
    pub screen_orientation: String,
    #[serde(default)]
    pub ignore_version: bool,
    #[serde(default = "default_true")]
    pub splash_autoclose: bool,
    #[serde(default = "default_true")]
    pub splash_waiting: bool,
    #[serde(default = "default_privacy_prompt")]
    pub privacy_prompt: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub modules: Vec<String>,
}

/// 扫描本地目录后返回的项目导入草稿
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedProjectDraft {
    pub folder_name: String,
    pub scanned_dir: String,
    pub scanned_files_count: usize,
    pub manifest_path: Option<String>,
    pub resource_type: String,
    #[serde(default = "default_project_kind")]
    pub project_kind: String,
    pub app_id: String,
    pub app_name: String,
    pub application_id: String,
    pub version_name: String,
    pub version_code: u32,
    pub abi_filters: Vec<String>,
    pub min_sdk: u32,
    pub target_sdk: u32,
    pub resource_source: ResourceSource,
    pub enabled_recipes: HashMap<String, EnabledRecipeState>,
    pub uts_detected: Vec<String>,
    pub native_plugins: Vec<NativePluginItem>,
    pub icon_path: String,
    pub splash_path: String,
    pub splash_is_nine_patch: bool,
}
