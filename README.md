# Basalt Studio

A lightweight, modern desktop launcher and manager for [Basalt](https://github.com/jesdga95/basalt) (local LLM inference engine optimized for NVIDIA Blackwell GPUs), built with **Tauri 2 + Rust + React**.

一款基于 **Tauri 2 + Rust + React** 构建的 [Basalt](https://github.com/jesdga95/basalt) 桌面启动器与管理工具，体积小、内存占用极低（~28 MB），开箱即用。

---

## Features / 核心功能

- **内置模型中心（断点续传 + 国内镜像）**：内置精选 `.basalt` 模型（官方 NVFP4、无审核版、16GB STQ 省显存版、Gemma 4）并支持粘贴任意 Hugging Face 仓库下载，支持 `hf-mirror.com` 镜像与大文件断点续传/暂停。
- **多模型快捷切换 & 通用客户端接入**：总览页直接下拉切换本地模型，实时展示生成速度（`tok/s`）与专家显存命中率；支持一键同步 DeepSeek Harness，并一键复制 Claude Code (Anthropic) / Cursor / OpenCode / Cherry Studio (OpenAI) 接入配置。
- **历史引擎管理 & Studio 自身更新**：支持查看/回退/清理旧版本 Basalt 引擎释放硬盘空间，并自动检测 Basalt Studio 自身新版本。
- **零配置独立 Python 环境（开箱即用）**：无需用户本机预装特定版本 Python 或 `uv`。更新或首次启动新版 Basalt（v0.8.0+）时，若本机没有 `uv` 会自动下载独立版 `uv.exe`，并在引擎目录内通过 `uv sync` 自动创建完全隔离的 `.venv`（不污染系统环境变量）；内置环境体检与一键修复按钮。
- **一键启停与重启模型（Win32 Job Object 托管）**：停止或退出时干净清理 `basalt.exe` 及后台 Python 子进程，彻底释放显存，不留僵尸进程。
- **Basalt 引擎自动更新**：对接 GitHub Releases（`jesdga95/basalt`），支持可选下载加速代理前缀，带实时下载进度条、自动停服解压与配置迁移。
- **傻瓜化场景预设**：内置 `主力平衡 512K (NVFP4 KV)`、`高精度稳妥 256K (INT8 KV)`、`极限超长 1M` 一键预设，不懂底层参数也能直接用。
- **实时硬件监控与运维**：实时展示 NVIDIA GPU 显存占用、温度、利用率与系统内存剩余，支持一键测试模型响应（`tok/s`）与一键清理服务端会话缓存（`POST /v1/cache/clear`）。
- **动态看图 & 客户端联动**：一键开启 `vision: dynamic`（平时零额外显存），支持一键复制 OpenAI/Anthropic 兼容 API 地址、打开 Basalt 中文 Web 控制台、同步配置到 DeepSeek Harness。
- **实时彩色日志 & 系统托盘常驻**：支持关闭窗口最小化到托盘或直接退出并释放显存（开机不自启，完全手动控制）。

---

## Tech Stack / 技术栈

- **Backend**: Rust, Tauri 2, Tokio, Reqwest, Windows Job Objects (`windows-sys`), `sysinfo`, `zip`
- **Frontend**: React 19, TypeScript, Vite 6, Lucide Icons

---

## Development / 本地开发与编译

### Prerequisites / 环境要求

- Windows 10/11 x64 (WebView2)
- [Node.js](https://nodejs.org/) 20+
- [Rust](https://rustup.rs/) (MSVC or GNU toolchain)
- [Basalt](https://github.com/jesdga95/basalt/releases) Windows x64 release & a `.basalt` model file

### Commands / 命令

```bash
# 1. Install frontend dependencies
npm install

# 2. Run in development mode
npm run tauri dev

# 3. Build release executable
npm run tauri build -- --no-bundle
```

The standalone executable will be generated at:
`src-tauri/target/release/basalt-studio.exe`

---

## Credits / 致谢

- [jesdga95/basalt](https://github.com/jesdga95/basalt) — The local Blackwell inference engine powered underneath.
- [Tauri](https://v2.tauri.app/) — Lightweight desktop app framework.

## License

[MIT](LICENSE)
