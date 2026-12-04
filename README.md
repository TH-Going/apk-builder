# apk-builder

面向 DCloud **uni-app** 与 **uni-app x** 的 Windows Android 离线打包桌面工具，基于 **Tauri v2 + Rust + React + Ant Design** 构建。

## 核心特性

- **双引擎离线打包**：自动识别 HBuilderX / Vite 工程，支持传统 `uni-app` 与 `uni-app x`（Vapor / VDOM）离线打包、自定义基座及 Debug 包构建。
- **零侵入式配置管理**：内置 `manifest.json` Android 配置面板，按源文件格式与注释原样局部修改；支持图标/启动图自动多密度切图与证书指纹解析。
- **编译环境托管**：自动检测与一键补齐 JDK、Node、轻量 Android SDK、无头编译器及多版本 DCloud 离线 SDK。
- **本地 MCP 接入**：内置回环地址 MCP Server，支持 AI 助手协助管理项目配置、执行预检与触发构建（证书密码仅托管于 Windows 凭据管理器，绝不对外暴露）。
- **官方签名自动更新**：内置 `tauri-plugin-updater`，通过 GitHub Releases `latest.json` 一键检查、验签下载并重启升级。

## 本地开发

环境要求：Node.js 20+、`pnpm`、Rust（stable）。

```bash
# 安装前端依赖
pnpm install

# 启动开发环境
pnpm tauri dev

# 构建安装包
pnpm tauri build
```

## 发布新版本

仓库已配置 [release.yml](.github/workflows/release.yml) 自动发布工作流：

1. 在 GitHub 仓库 `Settings -> Secrets and variables -> Actions` 中配置 `TAURI_SIGNING_PRIVATE_KEY`。
2. 更新 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 中的版本号。
3. 推送 `v*` 标签触发构建并自动发布安装包与 `latest.json`：

```bash
git tag v0.1.1
git push origin v0.1.1
```
