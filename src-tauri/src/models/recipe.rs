use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeField {
    pub key: String,
    pub label: String,
    #[serde(default = "default_field_type")]
    pub field_type: String, // "string" | "readonly_info"
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub placeholder: String,
}

fn default_field_type() -> String {
    "string".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecipeGradleConfig {
    #[serde(default)]
    pub repositories: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub manifest_placeholders: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecipeManifestConfig {
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub queries_packages: Vec<String>,
    #[serde(default)]
    pub application_snippets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DcloudPropertyEntry {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecipeDcloudProperties {
    #[serde(default)]
    pub features: Vec<DcloudPropertyEntry>,
    #[serde(default)]
    pub services: Vec<DcloudPropertyEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeGeneratedSource {
    pub target_subpath: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleRecipe {
    pub id: String,
    pub name: String,
    pub category: String,
    #[serde(default = "default_tag_color")]
    pub tag_color: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub fields: Vec<RecipeField>,
    #[serde(default)]
    pub sdk_libs: Vec<String>,
    #[serde(default)]
    pub gradle: RecipeGradleConfig,
    #[serde(default)]
    pub manifest: RecipeManifestConfig,
    #[serde(default)]
    pub dcloud_properties: RecipeDcloudProperties,
    #[serde(default)]
    pub generated_sources: Vec<RecipeGeneratedSource>,
}

fn default_tag_color() -> String {
    "blue".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AarInspectionResult {
    pub aar_path: String,
    pub file_name: String,
    pub package_name: Option<String>,
    pub permissions: Vec<String>,
    pub candidate_classes: Vec<String>,
}
