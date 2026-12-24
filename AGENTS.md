# Basalt Studio — AI Agent Handoff & Architecture Guide

> Repository: `https://github.com/fjlms365/basalt-studio`  
> Current Version: `v0.5.1` (2026-12-25)  
> Stack: **Tauri 2 (Rust)** + **React 19 / TypeScript / Vite 6**

---

## 1. Project Purpose

**Basalt Studio** is a lightweight (~5.5 MB exe, ~28–38 MB RAM) Windows desktop launcher, process manager, and auto-updater for [jesdga95/basalt](https://github.com/jesdga95/basalt) (a Blackwell-optimized local LLM inference engine). It is designed to work out-of-the-box for non-technical users, even on Windows machines with **no Python and no `uv` installed**.

---

## 2. File Structure

```text
basalt-studio/
├── src/
│   ├── App.tsx                 # Main 4-tab UI (Dashboard, Config, Updater, Logs)
│   ├── types.ts                # Shared TS interfaces matching Rust serde camelCase
│   ├── styles.css              # Dark obsidian theme + layout styles
│   └── main.tsx
├── src-tauri/
│   ├── Cargo.toml              # Rust dependencies (tauri 2, reqwest, tokio, zip, sysinfo, windows-sys)
│   ├── tauri.conf.json         # App config (identifier: com.basalt-studio.desktop)
│   ├── capabilities/default.json
│   └── src/
│       ├── main.rs             # Windows GUI subsystem entrypoint
│       ├── lib.rs              # Tauri commands, system tray, window close-to-tray behavior
│       ├── config.rs           # Settings persistence, basalt_config.json writer, uv/venv auto-bootstrap, engine manager, DSH sync
│       ├── models.rs           # Built-in Model Hub catalog, HF/hf-mirror repo parser, resumable .basalt downloader
│       ├── process.rs          # Win32 Job Object process manager + live stdout/stderr log streamer
│       ├── updater.rs          # GitHub Releases updater (4-thread strict 206 Range, web-redirect 403 fallback, Studio self-update, local zip import)
│       └── metrics.rs          # Basalt /health + /metrics live tok/s & hit% + nvidia-smi + sysinfo RAM telemetry
├── README.md
├── LICENSE                     # MIT
└── AGENTS.md                   # This file
```

---

## 3. Critical Engineering Decisions & Pitfalls to Preserve

1. **Win32 Job Object (`src-tauri/src/process.rs`)**
   - `basalt.exe serve` spawns a child Python `serve.server` process. We assign `basalt.exe` to a Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so stopping the model or quitting Studio cleans up both processes and frees VRAM completely.
   - `windows-sys` requires feature `Win32_Security` in addition to `Win32_System_JobObjects` for `CreateJobObjectW`.
   - Always pass `CREATE_NO_WINDOW (0x08000000)` on child `Command` invocations (`basalt.exe`, `nvidia-smi`, `reg`, `uv`) to prevent flashing console windows.

2. **GNU Toolchain `WebView2Loader.dll` Requirement**
   - When built with `x86_64-pc-windows-gnu` (MinGW), `webview2-com-sys` **dynamically** links `WebView2Loader.dll` (unlike MSVC static linking).
   - **NEVER ship `basalt-studio.exe` alone** when building with GNU: always package `Basalt Studio.exe` **together with** `src-tauri/target/release/WebView2Loader.dll` in a `.zip` archive (and copy `*.dll` beside the exe on local install).

3. **Zero-Config Isolated Python / `uv` Bootstrap (`src-tauri/src/config.rs`)**
   - Basalt v0.8.0+ dropped `requirements.txt` in favor of `pyproject.toml` + `uv.lock` (`uv sync --locked`).
   - `ensure_python_env_async()` checks `<engine_dir>\.venv\Scripts\python.exe` (and legacy `.basalt-runtime`). If missing:
     1. Finds `uv.exe` (Studio's own `%LOCALAPPDATA%\BasaltStudio\bin\uv.exe` → `PATH` → common user install dirs).
     2. If `uv` is not installed anywhere, automatically downloads standalone `uv-x86_64-pc-windows-msvc.zip` into `%LOCALAPPDATA%\BasaltStudio\bin\uv.exe`.
     3. Runs `uv sync --locked` inside `<engine_dir>` so each Basalt version gets an isolated `.venv` without touching the user's system Python or `PATH`.
   - **Important `uv` quirk**: Do NOT override `UV_DEFAULT_INDEX` when passing `--locked` if `uv.lock` pins `https://pypi.org/simple`, or `uv` may reject the lockfile index mismatch.

4. **Strict Download Integrity & Rate-Limit Immunity (`src-tauri/src/updater.rs`)**
   - **Strict HTTP 206**: Parallel Range downloads (`PARALLEL_CHUNKS = 4`) MUST require `StatusCode::PARTIAL_CONTENT` (206). Never accept `200 OK` for Range chunks (some GitHub mirrors ignore `Range` and return `200 OK` full-body or HTML, which corrupts the ZIP).
   - **ZIP Magic & Size Verification**: Probe `Range: bytes=0-3` for `PK\x03\x04` before starting parallel download, verify exact byte count per chunk (with 3x retry), and verify `PK\x03\x04` + total size before extraction.
   - **Windows System Proxy**: `detect_windows_proxy()` reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` (`ProxyEnable` + `ProxyServer`). Direct GitHub requests use the system proxy automatically; domestic mirrors bypass it.
   - **API 403 Fallback**: If `api.github.com` returns `403`/`429` (common on shared VPN IPs), `check_update_via_web_redirect()` falls back to `https://github.com/jesdga95/basalt/releases/latest` redirect URL to extract the latest tag and asset URL without API rate limits.
   - **Local `.zip` Import**: `install_from_local_zip` lets users import manually downloaded `basalt-*-windows-x64.zip` archives directly.

5. **Basalt v2 Config Schema Rules**
   - Basalt refuses unknown config keys (strict schema). Always check `docs/changelog/` of new Basalt releases before adding/removing keys in `write_basalt_config()`.
   - Basalt v0.8.0+ removed `--kv q4_0` (use `nvfp4`) and `--no-kv-pool` (use `--kv-pool full|on`).

---

## 4. Build & Release Workflow

```powershell
# Frontend typecheck + bundle
npm run build

# Build release binary (GNU toolchain override is configured in this repo)
npx tauri build --no-bundle
# Output:
#   src-tauri/target/release/basalt-studio.exe
#   src-tauri/target/release/WebView2Loader.dll
```

When publishing a new GitHub Release:
1. Bump version in `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`.
2. Build with `npx tauri build --no-bundle`.
3. Zip BOTH `Basalt Studio.exe` and `WebView2Loader.dll` into `Basalt-Studio-vX.Y.Z-windows-x64.zip`.
4. Commit, push `main`, and upload the `.zip` via `gh release create vX.Y.Z ...`.
