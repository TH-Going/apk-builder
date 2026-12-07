use crate::models::project::ProjectConfig;
use crate::models::recipe::ModuleRecipe;
use crate::models::settings::GlobalSettings;
use crate::services::{
    build_orchestrator, env_service, project_service, recipe_service, signing_service,
};
use crate::state::AppState;
use crate::utils::process::reveal_in_explorer;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolMeta {
    pub group: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
}

/// 全部 30 项非敏感 MCP 工具目录（供前端设置页展示与 MCP tools/list 共用）
pub fn catalog_meta() -> Vec<McpToolMeta> {
    vec![
        // 全局设置 (2)
        McpToolMeta { group: "全局设置", name: "settings_get", desc: "读取全局设置（数据目录、输出目录、命名模板、镜像与代理、构建偏好）" },
        McpToolMeta { group: "全局设置", name: "settings_update", desc: "更新全部非敏感全局设置并实时同步桌面 UI（不含 MCP 自身启停与端口）" },
        // 环境与 SDK (6)
        McpToolMeta { group: "环境与 SDK", name: "env_check_status", desc: "全量检测 mise、JDK、Node/pnpm、Android SDK、DCloud SDK 与 HBX CLI" },
        McpToolMeta { group: "环境与 SDK", name: "env_install_mise_tools", desc: "通过 mise 自动安装指定版本 JDK / Node / pnpm" },
        McpToolMeta { group: "环境与 SDK", name: "env_bootstrap_android_sdk", desc: "免 Android Studio 一键下载并初始化轻量 Android Command-line Tools (sdkmanager)" },
        McpToolMeta { group: "环境与 SDK", name: "env_install_uni_compiler", desc: "一键安装独立托管的 uni-app 无头编译器（免装/免开 HBuilderX）" },
        McpToolMeta { group: "环境与 SDK", name: "env_install_android_components", desc: "调用 sdkmanager 补齐 platforms / build-tools 并自动接受协议" },
        McpToolMeta { group: "环境与 SDK", name: "env_inspect_dcloud_sdk", desc: "扫描并校验本地 DCloud 离线 SDK 目录及版本配套要求" },
        McpToolMeta { group: "环境与 SDK", name: "env_register_dcloud_sdk", desc: "登记新的 DCloud 离线 SDK 版本 Profile" },
        McpToolMeta { group: "环境与 SDK", name: "env_remove_dcloud_sdk", desc: "移除已登记的 DCloud 离线 SDK Profile" },
        // 项目全生命周期 (9)
        McpToolMeta { group: "项目管理", name: "project_list", desc: "列出全部已配置的 Android 离线打包项目" },
        McpToolMeta { group: "项目管理", name: "project_get", desc: "获取单个项目的完整非敏感配置详情" },
        McpToolMeta { group: "项目管理", name: "project_scan_directory", desc: "扫描本地 uni-app 目录自动提取 manifest.json / sdkConfigs / UTS / AAR 与图标" },
        McpToolMeta { group: "项目管理", name: "project_create", desc: "创建新项目配置（默认以文件夹名作为项目名）" },
        McpToolMeta { group: "项目管理", name: "project_update", desc: "修改项目全部非敏感配置（基础/版本/构建/资源/图标/模块/UTS/插件/证书路径）" },
        McpToolMeta { group: "项目管理", name: "project_duplicate", desc: "复制已有项目配置生成副本" },
        McpToolMeta { group: "项目管理", name: "project_delete", desc: "删除指定项目配置及其工作区" },
        McpToolMeta { group: "项目管理", name: "project_inspect_resource", desc: "重新解析项目资源的 manifest.json 并刷新 uni_modules 探测" },
        McpToolMeta { group: "项目管理", name: "project_clean_workspace", desc: "清理指定项目的 Gradle 工作区构建缓存" },
        // 配方与插件 (5)
        McpToolMeta { group: "配方与插件", name: "recipe_list", desc: "列出全部内置与自定义三方模块 JSON 配方及字段 Schema" },
        McpToolMeta { group: "配方与插件", name: "recipe_upsert", desc: "新增或编辑自定义三方模块 JSON 配方（热扩展新 SDK 模块）" },
        McpToolMeta { group: "配方与插件", name: "recipe_delete", desc: "删除自定义三方模块配方" },
        McpToolMeta { group: "配方与插件", name: "recipe_reload", desc: "热重载 recipes/ 目录下的全部 JSON 配方并同步 UI" },
        McpToolMeta { group: "配方与插件", name: "plugin_inspect_aar", desc: "解析本地自研 .aar 文件，提取权限与候选入口类名" },
        // 证书只读 (1)
        McpToolMeta { group: "证书只读", name: "signing_inspect_keystore", desc: "只读获取证书 SHA1 / MD5 / SHA256 / Alias / 有效期及凭据状态（绝不返回密码）" },
        // 构建与交付 (7)
        McpToolMeta { group: "构建与交付", name: "build_preflight_check", desc: "执行打包前置预检，返回全部检查项与阻塞项定位" },
        McpToolMeta { group: "构建与交付", name: "build_start", desc: "启动指定项目的异步 APK 构建流水线，返回 build_id" },
        McpToolMeta { group: "构建与交付", name: "build_get_status", desc: "查询当前构建阶段（1~5）、进度、结果产物与中文排障诊断" },
        McpToolMeta { group: "构建与交付", name: "build_read_logs", desc: "分页读取已脱敏的实时/历史 Gradle 构建日志" },
        McpToolMeta { group: "构建与交付", name: "build_cancel", desc: "中止运行中的构建任务并清理 Windows 进程树" },
        McpToolMeta { group: "构建与交付", name: "build_get_history", desc: "查询历史出包记录（版本、体积、耗时、产物路径）" },
        McpToolMeta { group: "构建与交付", name: "artifact_reveal_in_explorer", desc: "在 Windows 资源管理器中打开输出目录并高亮选中 APK" },
    ]
}

/// 构造 MCP `tools/list` 规范数组
pub fn list_tools_schema() -> Vec<Value> {
    catalog_meta()
        .into_iter()
        .map(|m| {
            let schema = input_schema_for(m.name);
            json!({
                "name": m.name,
                "description": format!("[{}] {}", m.group, m.desc),
                "inputSchema": schema
            })
        })
        .collect()
}

fn input_schema_for(name: &str) -> Value {
    match name {
        "settings_get" | "env_check_status" | "env_install_uni_compiler" | "project_list" | "recipe_list" | "recipe_reload" => {
            json!({ "type": "object", "properties": {}, "additionalProperties": false })
        }
        "settings_update" => json!({
            "type": "object",
            "properties": { "settings": { "type": "object", "description": "GlobalSettings 对象（mcp 字段会被忽略以保护连接）" } },
            "required": ["settings"]
        }),
        "env_install_mise_tools" => json!({
            "type": "object",
            "properties": { "tools": { "type": "array", "items": { "type": "string" }, "description": "如 [\"java@temurin-17\", \"node@20.18.0\"]" } },
            "required": ["tools"]
        }),
        "env_bootstrap_android_sdk" => json!({
            "type": "object",
            "properties": { "targetDir": { "type": "string", "description": "可选，留空自动安装到 <dataRoot>/runtime/android-sdk" } }
        }),
        "env_install_android_components" => json!({
            "type": "object",
            "properties": { "components": { "type": "array", "items": { "type": "string" }, "description": "如 [\"platforms;android-36\", \"build-tools;36.0.0\"]" } },
            "required": ["components"]
        }),
        "env_inspect_dcloud_sdk" | "env_register_dcloud_sdk" => json!({
            "type": "object",
            "properties": { "sdkRoot": { "type": "string", "description": "解压后的 DCloud Android 离线 SDK 根目录" } },
            "required": ["sdkRoot"]
        }),
        "env_remove_dcloud_sdk" => json!({
            "type": "object",
            "properties": { "sdkId": { "type": "string" } },
            "required": ["sdkId"]
        }),
        "project_scan_directory" => json!({
            "type": "object",
            "properties": { "dirPath": { "type": "string", "description": "本地 uni-app 项目目录或导出资源目录" } },
            "required": ["dirPath"]
        }),
        "project_create" | "project_update" => json!({
            "type": "object",
            "properties": { "project": { "type": "object", "description": "ProjectConfig 完整 JSON 对象" } },
            "required": ["project"]
        }),
        "project_get" | "project_duplicate" | "project_delete" | "project_inspect_resource"
        | "project_clean_workspace" | "build_preflight_check" | "build_start" => json!({
            "type": "object",
            "properties": { "projectId": { "type": "string" } },
            "required": ["projectId"]
        }),
        "recipe_upsert" => json!({
            "type": "object",
            "properties": { "recipe": { "type": "object", "description": "ModuleRecipe JSON 对象" } },
            "required": ["recipe"]
        }),
        "recipe_delete" => json!({
            "type": "object",
            "properties": { "recipeId": { "type": "string" } },
            "required": ["recipeId"]
        }),
        "plugin_inspect_aar" => json!({
            "type": "object",
            "properties": { "aarPath": { "type": "string" } },
            "required": ["aarPath"]
        }),
        "signing_inspect_keystore" => json!({
            "type": "object",
            "properties": {
                "projectId": { "type": "string", "description": "项目 ID（自动使用本地凭据库已保存的密码只读提取指纹）" }
            },
            "required": ["projectId"]
        }),
        "build_get_status" | "build_cancel" => json!({
            "type": "object",
            "properties": { "buildId": { "type": "string", "description": "可选，省略则针对最近一次构建" } }
        }),
        "build_read_logs" => json!({
            "type": "object",
            "properties": {
                "buildId": { "type": "string" },
                "offset": { "type": "integer", "default": 0 },
                "limit": { "type": "integer", "default": 150 },
                "level": { "type": "string", "enum": ["all", "stage", "error"] }
            }
        }),
        "build_get_history" => json!({
            "type": "object",
            "properties": { "projectId": { "type": "string", "description": "可选，按项目过滤" } }
        }),
        "artifact_reveal_in_explorer" => json!({
            "type": "object",
            "properties": { "path": { "type": "string", "description": "APK 文件或输出目录路径" } },
            "required": ["path"]
        }),
        _ => json!({ "type": "object", "properties": {} }),
    }
}

/// 分发执行 MCP `tools/call`（严格仅限 30 项非敏感工具）
pub async fn dispatch_tool(state: &AppState, name: &str, args: Value) -> Result<Value, String> {
    let get_str = |k: &str| -> Result<String, String> {
        args.get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("缺少必需字符串参数: {k}"))
    };

    match name {
        "settings_get" => serde_json::to_value(state.get_settings()).map_err(|e| e.to_string()),
        "settings_update" => {
            let val = args.get("settings").cloned().ok_or("缺少 settings 对象")?;
            let mut next: GlobalSettings =
                serde_json::from_value(val).map_err(|e| format!("settings 格式无效: {e}"))?;
            // 保护 MCP 自身启停与端口不被 AI 误改断开连接
            next.mcp = state.get_settings().mcp;
            let saved = state.save_settings(next).map_err(|e| e.to_string())?;
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }

        "env_check_status" => {
            let report = env_service::check_env_status(state)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::to_value(report).map_err(|e| e.to_string())
        }
        "env_install_mise_tools" => {
            let tools: Vec<String> = serde_json::from_value(
                args.get("tools").cloned().ok_or("缺少 tools 数组")?,
            )
            .map_err(|e| e.to_string())?;
            env_service::install_mise_tools(state, tools.clone())
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "installed": tools }))
        }
        "env_bootstrap_android_sdk" => {
            let dir = args
                .get("targetDir")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let installed_dir = env_service::bootstrap_android_sdk(state, dir)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "androidSdkDir": installed_dir }))
        }
        "env_install_uni_compiler" => {
            let dir = env_service::install_uni_compiler(state)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "compilerDir": dir }))
        }
        "env_install_android_components" => {
            let components: Vec<String> = serde_json::from_value(
                args.get("components")
                    .cloned()
                    .ok_or("缺少 components 数组")?,
            )
            .map_err(|e| e.to_string())?;
            env_service::install_android_components(state, components.clone())
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "installed": components }))
        }
        "env_inspect_dcloud_sdk" => {
            let root = get_str("sdkRoot")?;
            let info = env_service::inspect_dcloud_sdk(&root).map_err(|e| e.to_string())?;
            serde_json::to_value(info).map_err(|e| e.to_string())
        }
        "env_register_dcloud_sdk" => {
            let root = get_str("sdkRoot")?;
            let profile =
                env_service::register_dcloud_sdk(state, &root).map_err(|e| e.to_string())?;
            serde_json::to_value(profile).map_err(|e| e.to_string())
        }
        "env_remove_dcloud_sdk" => {
            let id = get_str("sdkId")?;
            env_service::remove_dcloud_sdk(state, &id).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "removed": id }))
        }

        "project_list" => {
            let list = project_service::list_projects(state).map_err(|e| e.to_string())?;
            serde_json::to_value(list).map_err(|e| e.to_string())
        }
        "project_get" => {
            let id = get_str("projectId")?;
            let p = project_service::get_project(state, &id).map_err(|e| e.to_string())?;
            serde_json::to_value(p).map_err(|e| e.to_string())
        }
        "project_scan_directory" => {
            let dir = get_str("dirPath")?;
            let draft = project_service::scan_directory(&dir).map_err(|e| e.to_string())?;
            serde_json::to_value(draft).map_err(|e| e.to_string())
        }
        "project_create" | "project_update" => {
            let val = args.get("project").cloned().ok_or("缺少 project 对象")?;
            let proj: ProjectConfig =
                serde_json::from_value(val).map_err(|e| format!("project 格式无效: {e}"))?;
            let saved = project_service::save_project(state, proj).map_err(|e| e.to_string())?;
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }
        "project_duplicate" => {
            let id = get_str("projectId")?;
            let dup = project_service::duplicate_project(state, &id).map_err(|e| e.to_string())?;
            serde_json::to_value(dup).map_err(|e| e.to_string())
        }
        "project_delete" => {
            let id = get_str("projectId")?;
            project_service::delete_project(state, &id).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "deleted": id }))
        }
        "project_inspect_resource" => {
            let id = get_str("projectId")?;
            let draft = project_service::inspect_project_resource(state, &id)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(draft).map_err(|e| e.to_string())
        }
        "project_clean_workspace" => {
            let id = get_str("projectId")?;
            project_service::clean_workspace(state, &id).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "cleaned": id }))
        }

        "recipe_list" => {
            let list = recipe_service::list_recipes(state).map_err(|e| e.to_string())?;
            serde_json::to_value(list).map_err(|e| e.to_string())
        }
        "recipe_upsert" => {
            let val = args.get("recipe").cloned().ok_or("缺少 recipe 对象")?;
            let recipe: ModuleRecipe =
                serde_json::from_value(val).map_err(|e| format!("recipe 格式无效: {e}"))?;
            let saved = recipe_service::upsert_recipe(state, recipe).map_err(|e| e.to_string())?;
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }
        "recipe_delete" => {
            let id = get_str("recipeId")?;
            recipe_service::delete_recipe(state, &id).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "deleted": id }))
        }
        "recipe_reload" => {
            let list = recipe_service::list_recipes(state).map_err(|e| e.to_string())?;
            state.emit_state_synced("recipes", None);
            Ok(json!({ "ok": true, "count": list.len() }))
        }
        "plugin_inspect_aar" => {
            let path = get_str("aarPath")?;
            let info = recipe_service::inspect_aar(&path).map_err(|e| e.to_string())?;
            serde_json::to_value(info).map_err(|e| e.to_string())
        }

        "signing_inspect_keystore" => {
            let pid = get_str("projectId")?;
            let proj = project_service::get_project(state, &pid).map_err(|e| e.to_string())?;
            let info = signing_service::inspect_keystore(
                state,
                &proj.signing.keystore_path,
                &proj.signing.key_alias,
                None,
                Some(&pid),
            )
            .await
            .map_err(|e| e.to_string())?;
            serde_json::to_value(info).map_err(|e| e.to_string())
        }

        "build_preflight_check" => {
            let pid = get_str("projectId")?;
            let report =
                build_orchestrator::preflight_check(state, &pid).map_err(|e| e.to_string())?;
            serde_json::to_value(report).map_err(|e| e.to_string())
        }
        "build_start" => {
            let pid = get_str("projectId")?;
            let snap = build_orchestrator::start_build_with_source(state, &pid, "mcp")
                .map_err(|e| e.to_string())?;
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        "build_get_status" => {
            let bid = args.get("buildId").and_then(|v| v.as_str());
            let snap =
                build_orchestrator::get_build_status(state, bid).map_err(|e| e.to_string())?;
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        "build_read_logs" => {
            let bid = args.get("buildId").and_then(|v| v.as_str());
            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(150) as usize;
            let level = args.get("level").and_then(|v| v.as_str());
            let page = build_orchestrator::read_build_logs(state, bid, offset, limit, level)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(page).map_err(|e| e.to_string())
        }
        "build_cancel" => {
            let bid = args.get("buildId").and_then(|v| v.as_str());
            build_orchestrator::cancel_build(state, bid)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true }))
        }
        "build_get_history" => {
            let pid = args.get("projectId").and_then(|v| v.as_str());
            let items = build_orchestrator::get_history(state, pid).map_err(|e| e.to_string())?;
            serde_json::to_value(items).map_err(|e| e.to_string())
        }
        "artifact_reveal_in_explorer" => {
            let path = get_str("path")?;
            reveal_in_explorer(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true, "path": path }))
        }

        _ => Err(format!("未知或被安全策略禁止的 MCP 工具: {name}")),
    }
}
