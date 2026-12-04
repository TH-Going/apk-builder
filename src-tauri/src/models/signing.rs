use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SigningMetadata {
    #[serde(default)]
    pub keystore_path: String,
    #[serde(default)]
    pub key_alias: String,
    #[serde(default)]
    pub has_saved_secret: bool,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub md5: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub valid_until: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeystoreInspectResult {
    pub keystore_path: String,
    pub key_alias: String,
    pub aliases: Vec<String>,
    pub sha1: String,
    pub md5: String,
    pub sha256: String,
    pub valid_until: String,
    pub has_saved_secret: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateKeystoreRequest {
    pub project_id: String,
    pub keystore_path: String,
    pub key_alias: String,
    pub store_password: String,
    pub key_password: String,
    pub common_name: String,
    pub validity_years: u32,
}

/// 仅后端内部使用，不对外序列化传输
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SigningSecret {
    pub store_password: String,
    pub key_password: String,
}
