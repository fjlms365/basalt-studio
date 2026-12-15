# Basalt Studio

A lightweight, modern desktop launcher and manager for [Basalt](https://github.com/jesdga95/basalt) (local LLM inference engine optimized for NVIDIA Blackwell GPUs), built with **Tauri 2 + Rust + React**.

一款基于 **Tauri 2 + Rust + React** 构建的 [Basalt](https://github.com/jesdga95/basalt) 桌面启动器与管理工具，体积小、内存占用极低（~28 MB），开箱即用。

---

## Features / 核心功能

- **一键启停与重启模型（Win32 Job Object 托管）**：停止或退出时干净清理 `basalt.exe` 及后台 Python 子进程，彻底释放显存，不留僵尸进程。
- **Basalt 引擎自动更新**：对接 GitHub Releases（`jesdga95/basalt`），支持可选下载加速代理前缀，带实时下载进度条、自动停服解压与配置迁移。
- **傻瓜化场景预设**：内置 `主力平衡 512K (NVFP4 KV)`、`高精度稳妥 256K (INT8 KV)`、`极限超长 1M` 一键预设，不懂底层参数也能直接用。
- **实时硬件监控**：实时展示 NVIDIA GPU 显存占用、温度、利用率与系统内存剩余，支持一键测试模型响应与 `tok/s`。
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
