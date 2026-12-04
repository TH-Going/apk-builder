---
name: apk-builder
description: 通过本地 apk-builder MCP 接管 DCloud (uni-app / uni-app x) Android 离线打包应用的全部非敏感功能：读写全局设置与镜像代理、管理 mise/Android SDK/DCloud 离线 SDK、扫描本地目录创建与更新项目、维护三方模块 JSON 配方与 UTS/自研 AAR 插件、只读核对签名指纹、执行前置预检、触发 APK 构建、读取脱敏 Gradle 日志排障及打开产物目录。
---

# apk-builder 全功能非敏感操作指引

本 MCP 接管 apk-builder 桌面端**全部非敏感能力**，任何修改都会实时同步刷新桌面 UI。

## 1. 全局设置与环境 SDK 治理
- 查看或修改数据根目录、输出目录、APK 命名模板、HBX CLI 路径、阿里云/Gradle 镜像、代理及构建偏好：调用 `settings_get` / `settings_update`。
- 环境体检与自动修复：调用 `env_check_status`，缺啥补啥（`env_install_mise_tools`、`env_install_android_components`）。
- 管理团队离线 SDK 版本库：调用 `env_inspect_dcloud_sdk`、`env_register_dcloud_sdk`、`env_remove_dcloud_sdk`。

## 2. 项目全生命周期与模块配方
- 新建项目：优先调用 `project_scan_directory` 扫描本地 uni-app 目录（自动提取 `manifest.json`、`sdkConfigs`、UTS、原生 `.aar` 与图标，默认项目名为文件夹名），确认后调用 `project_create`。
- 日常维护：使用 `project_list` / `project_get` / `project_update` / `project_duplicate` / `project_delete` / `project_inspect_resource` / `project_clean_workspace`。
- 三方模块与插件：先用 `recipe_list` 查看现有配方 Schema；需要接入新三方 SDK 时可直接用 `recipe_upsert` + `recipe_reload` 热扩展 JSON 配方；接入自研 `.aar` 前先用 `plugin_inspect_aar` 解析权限和类名。

## 3. 证书只读、构建排障与交付
- 查询证书指纹（SHA1 / MD5 / SHA256 / 有效期）及是否已存密码：仅调用只读工具 `signing_inspect_keystore`。
- 构建闭环：先执行 `build_preflight_check` 排除阻塞项 → 调用 `build_start` → 用 `build_get_status` 与 `build_read_logs` 跟踪进度与排查报错 → 成功后可调用 `artifact_reveal_in_explorer` 定位 APK，或用 `build_get_history` 查阅历史记录；需要中途停止时调 `build_cancel`。

## 4. 安全红线（唯一排除的敏感区）
- **严禁**向用户索要、传输或明文记录 Keystore 密码；证书密码录入与生成仅由用户在桌面端本地完成（托管于 Windows 凭据管理器）。
- MCP 不暴露密码写入、证书私钥生成及 MCP 自身启停/端口接口；如预检提示缺少签名凭据，请提示用户在桌面端「打包配置 → 签名证书」手动录入密码。
