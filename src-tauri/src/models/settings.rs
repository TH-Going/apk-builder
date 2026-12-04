use crate::utils::paths::default_data_root;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeMode {
    ManagedMise,
    SystemMise,
    ManualPaths,
}

impl Default for RuntimeMode {
    fn default() -> Self {
        Self::ManagedMise
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MiseSettings {
    #[serde(default)]
    pub mode: RuntimeMode,
    pub manual_java_home: Option<String>,
    pub manual_node_dir: Option<String>,
    #[serde(default = "default_node_mirror")]
    pub node_mirror_url: String,
}

fn default_node_mirror() -> String {
    "https://npmmirror.com/mirrors/node/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettings {
    #[serde(default = "default_true")]
    pub use_aliyun_maven: bool,
    #[serde(default = "default_true")]
    pub use_gradle_mirror: bool,
    #[serde(default)]
    pub http_proxy: String,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            use_aliyun_maven: true,
            use_gradle_mirror: true,
            http_proxy: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DcloudSdkProfile {
    pub id: String,
    pub label: String,
    pub sdk_root: String,
    pub template_id: String,
    /// SDK 类型："uniapp" | "uniappx_vapor" | "uniappx_vdom"
    #[serde(default = "default_sdk_kind")]
    pub sdk_kind: String,
    pub required_java: String,
    pub default_compile_sdk: u32,
    pub default_build_tools: String,
    pub gradle_version: String,
    pub agp_version: String,
    #[serde(default)]
    pub base_aars_count: usize,
}

fn default_sdk_kind() -> String {
    "uniapp".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            port: default_mcp_port(),
        }
    }
}

fn default_mcp_port() -> u16 {
    19876
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSettings {
    pub data_root: String,
    pub default_output_dir: String,
    pub apk_name_template: String,
    pub mise: MiseSettings,
    pub android_sdk_dir: String,
    pub hbuilderx_cli_path: String,
    #[serde(default)]
    pub dcloud_sdks: Vec<DcloudSdkProfile>,
    #[serde(default)]
    pub network: NetworkSettings,
    #[serde(default)]
    pub mcp: McpSettings,
    #[serde(default = "default_true")]
    pub auto_reveal_after_build: bool,
    #[serde(default = "default_true")]
    pub redact_logs: bool,
    #[serde(default = "default_concurrency")]
    pub build_concurrency: String, // "serial" | "parallel"
}

fn default_concurrency() -> String {
    "serial".to_string()
}

impl Default for GlobalSettings {
    fn default() -> Self {
        let root = default_data_root();
        let _ = std::fs::create_dir_all(&root);
        let output = root.join("outputs");
        // 若系统明确设置了已存在的 ANDROID_HOME / ANDROID_SDK_ROOT 则复用，否则统一放入安装目录 cache 下
        let detected_android = std::env::var("ANDROID_HOME")
            .or_else(|_| std::env::var("ANDROID_SDK_ROOT"))
            .ok()
            .filter(|p| !p.trim().is_empty() && PathBuf::from(p).exists())
            .unwrap_or_else(|| {
                root.join("runtime")
                    .join("android-sdk")
                    .to_string_lossy()
                    .to_string()
            });

        Self {
            data_root: root.to_string_lossy().to_string(),
            default_output_dir: output.to_string_lossy().to_string(),
            apk_name_template: "{appName}_v{versionName}_{date}".to_string(),
            mise: MiseSettings::default(),
            android_sdk_dir: detected_android,
            hbuilderx_cli_path: String::new(),
            dcloud_sdks: Vec::new(),
            network: NetworkSettings::default(),
            mcp: McpSettings::default(),
            auto_reveal_after_build: true,
            redact_logs: true,
            build_concurrency: "serial".to_string(),
        }
    }
}

impl GlobalSettings {
    pub fn data_root_path(&self) -> PathBuf {
        PathBuf::from(&self.data_root)
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.data_root_path().join("projects")
    }

    pub fn recipes_dir(&self) -> PathBuf {
        self.data_root_path().join("recipes")
    }

    pub fn workspaces_dir(&self) -> PathBuf {
        self.data_root_path().join("workspaces")
    }

    pub fn mise_root_dir(&self) -> PathBuf {
        self.data_root_path().join("runtime").join("mise")
    }

    pub fn gradle_user_home_dir(&self) -> PathBuf {
        self.data_root_path().join("runtime").join("gradle-home")
    }

    pub fn android_user_home_dir(&self) -> PathBuf {
        self.data_root_path().join("runtime").join("android-home")
    }
}
