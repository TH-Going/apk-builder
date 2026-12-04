# Sidecar Binaries

此目录用于存放 Tauri `externalBin` 所需的 `mise-x86_64-pc-windows-msvc.exe`。

因二进制文件较大，未提交至 Git 仓库：
- **GitHub Actions 发布**：`.github/workflows/release.yml` 会在构建前自动从 `jdx/mise` Releases 下载。
- **本地开发构建**：请从 [jdx/mise Releases](https://github.com/jdx/mise/releases) 下载 `windows-x64.zip`，将其中的 `mise.exe` 重命名为 `mise-x86_64-pc-windows-msvc.exe` 放入本目录。
