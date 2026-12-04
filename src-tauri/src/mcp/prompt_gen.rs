use crate::state::AppState;
use std::path::PathBuf;

/// 加载内置的唯一融合 Skill（name: apk-builder）
pub fn load_embedded_skill_markdown(state: &AppState) -> String {
    let candidates = [
        state.resource_dir.join("resources").join("skill").join("SKILL.md"),
        state.resource_dir.join("skill").join("SKILL.md"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("skill")
            .join("SKILL.md"),
    ];
    for c in candidates {
        if let Ok(content) = std::fs::read_to_string(c) {
            return content;
        }
    }
    include_str!("../../resources/skill/SKILL.md").to_string()
}

/// 生成「复制给 AI 自动配置」完整提示词（仅输出唯一融合 Skill: apk-builder）
pub fn build_ai_setup_prompt(state: &AppState) -> String {
    let settings = state.get_settings();
    let mcp_url = format!("http://127.0.0.1:{}/mcp", settings.mcp.port);
    let skill_md = load_embedded_skill_markdown(state);

    format!(
        r#"请帮我自动接入本地「apk-builder」MCP 服务，并仅创建/更新唯一一个名为 `apk-builder` 的融合 Skill（不要拆分成多个子 Skill）：

## 第一步：配置 MCP Server（仅本机回环访问）
在你的 MCP 配置中添加：
```json
{{
  "mcpServers": {{
    "apk-builder": {{
      "url": "{mcp_url}",
      "transport": "streamable-http"
    }}
  }}
}}
```

## 第二步：创建/覆盖唯一融合 Skill（路径：`apk-builder/SKILL.md`）
```markdown
{skill_md}```

## 第三步：连通性验证
完成接入后，请调用 `env_check_status` 和 `project_list` 验证 MCP 连通性并向我汇报当前环境与项目概况。"#
    )
}
