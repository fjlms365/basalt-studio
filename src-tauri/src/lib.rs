mod config;
mod metrics;
mod models;
mod process;
mod updater;

use config::{
    check_env_diagnostics, delete_engine_dir, ensure_python_env_async, find_basalt_python,
    list_installed_engines, load_settings, save_settings, scan_models, sync_to_dsh, EnvDiagnostics,
    InstalledEngine, LauncherSettings, ModelInfo,
};
use metrics::{collect_status, SystemStatus};
use models::{
    curated_catalog, default_models_dir, download_model_resumable, list_hf_basalt_files,
    CatalogModel, HfBasaltFile,
};
use process::ProcessManager;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, State, WindowEvent,
};
use updater::{
    check_studio_self_update, check_update, detect_installed_version, download_and_install,
    install_from_local_zip, probe_mirrors, MirrorResult, StudioUpdateInfo, UpdateInfo,
};

pub struct AppState {
    pub settings: Mutex<LauncherSettings>,
    pub proc_mgr: Mutex<ProcessManager>,
    pub dl_cancel: Arc<AtomicBool>,
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> LauncherSettings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_launcher_settings(
    state: State<'_, AppState>,
    settings: LauncherSettings,
) -> Result<(), String> {
    save_settings(&settings)?;
    *state.settings.lock().unwrap() = settings;
    Ok(())
}

#[tauri::command]
fn scan_local_models(state: State<'_, AppState>) -> Vec<ModelInfo> {
    let settings = state.settings.lock().unwrap().clone();
    scan_models(&settings)
}

#[tauri::command]
fn get_installed_version(state: State<'_, AppState>) -> String {
    let dir = state.settings.lock().unwrap().engine_dir.clone();
    detect_installed_version(&dir)
}

#[tauri::command]
fn get_installed_engines(state: State<'_, AppState>) -> Vec<InstalledEngine> {
    let settings = state.settings.lock().unwrap().clone();
    list_installed_engines(&settings)
}

#[tauri::command]
fn remove_installed_engine(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let settings = state.settings.lock().unwrap().clone();
    delete_engine_dir(&settings, &path)
}

#[tauri::command]
fn get_curated_models() -> Vec<CatalogModel> {
    curated_catalog()
}

#[tauri::command]
async fn query_hf_models(repo: String, use_hf_mirror: bool) -> Result<Vec<HfBasaltFile>, String> {
    list_hf_basalt_files(&repo, use_hf_mirror).await
}

#[tauri::command]
async fn start_model_download(
    app: AppHandle,
    state: State<'_, AppState>,
    repo: String,
    filename: String,
    use_hf_mirror: bool,
) -> Result<String, String> {
    let cur_model = state.settings.lock().unwrap().model_path.clone();
    let dest_dir = default_models_dir(&cur_model);
    state.dl_cancel.store(false, Ordering::Relaxed);
    let cancel = Arc::clone(&state.dl_cancel);
    download_model_resumable(&app, &repo, &filename, dest_dir, use_hf_mirror, cancel).await
}

#[tauri::command]
fn cancel_model_download(state: State<'_, AppState>) {
    state.dl_cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
async fn check_studio_update(state: State<'_, AppState>) -> Result<StudioUpdateInfo, String> {
    let proxy = state.settings.lock().unwrap().github_proxy.clone();
    check_studio_self_update(&proxy).await
}

#[tauri::command]
async fn get_status(state: State<'_, AppState>) -> Result<SystemStatus, String> {
    let port = state.settings.lock().unwrap().port;
    let managed = state.proc_mgr.lock().unwrap().is_running();
    Ok(collect_status(port, managed).await)
}

#[tauri::command]
fn get_env_diagnostics(state: State<'_, AppState>) -> EnvDiagnostics {
    let settings = state.settings.lock().unwrap().clone();
    check_env_diagnostics(&settings)
}

#[tauri::command]
async fn repair_python_env(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let settings = state.settings.lock().unwrap().clone();
    let engine_dir = PathBuf::from(&settings.engine_dir);
    if !engine_dir.is_dir() {
        return Err(format!("引擎目录不存在: {}", settings.engine_dir));
    }
    state.proc_mgr.lock().unwrap().push_log(
        Some(&app),
        "[studio] 正在重建独立 Python 依赖环境 (uv sync)...".into(),
    );
    let py = ensure_python_env_async(&engine_dir, &settings.github_proxy, true).await?;
    let msg = format!("Python 独立环境就绪: {}", py.display());
    state.proc_mgr.lock().unwrap().push_log(Some(&app), format!("[studio] {}", msg));
    Ok(msg)
}

#[tauri::command]
async fn start_basalt(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.settings.lock().unwrap().clone();
    let engine_dir = PathBuf::from(&settings.engine_dir);

    // Zero-config guarantee: if the engine dir lacks a .venv, auto-bootstrap uv + isolated Python
    if engine_dir.is_dir() && find_basalt_python(&engine_dir).is_none() {
        state.proc_mgr.lock().unwrap().push_log(
            Some(&app),
            "[studio] 检测到当前引擎目录缺少独立 Python 环境，正在自动准备 uv 并同步依赖...".into(),
        );
        ensure_python_env_async(&engine_dir, &settings.github_proxy, false).await?;
    }

    let mut mgr = state.proc_mgr.lock().unwrap();
    mgr.start(&app, &settings)
}

#[tauri::command]
fn stop_basalt(
    app: AppHandle,
    state: State<'_, AppState>,
    include_external: Option<bool>,
) -> Result<(), String> {
    let mut mgr = state.proc_mgr.lock().unwrap();
    mgr.stop(Some(&app), include_external.unwrap_or(true));
    Ok(())
}

#[tauri::command]
async fn restart_basalt(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut mgr = state.proc_mgr.lock().unwrap();
        mgr.stop(Some(&app), true);
    }
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let settings = state.settings.lock().unwrap().clone();
    let engine_dir = PathBuf::from(&settings.engine_dir);
    if engine_dir.is_dir() && find_basalt_python(&engine_dir).is_none() {
        ensure_python_env_async(&engine_dir, &settings.github_proxy, false).await?;
    }
    let mut mgr = state.proc_mgr.lock().unwrap();
    mgr.start(&app, &settings)
}

#[tauri::command]
fn get_logs(state: State<'_, AppState>) -> Vec<String> {
    state.proc_mgr.lock().unwrap().get_logs()
}

#[tauri::command]
fn clear_logs(state: State<'_, AppState>) {
    state.proc_mgr.lock().unwrap().clear_logs();
}

#[tauri::command]
async fn check_basalt_update(state: State<'_, AppState>) -> Result<UpdateInfo, String> {
    let settings = state.settings.lock().unwrap().clone();
    check_update(&settings).await
}

#[tauri::command]
async fn probe_github_mirrors() -> Vec<MirrorResult> {
    probe_mirrors().await
}

#[tauri::command]
async fn install_basalt_update(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    tag_name: String,
    auto_restart: bool,
) -> Result<String, String> {
    let (old_dir, proxy, was_running) = {
        let s = state.settings.lock().unwrap();
        let running = state.proc_mgr.lock().unwrap().is_running();
        (s.engine_dir.clone(), s.github_proxy.clone(), running)
    };

    // Stop Basalt before extracting/switching
    {
        let mut mgr = state.proc_mgr.lock().unwrap();
        mgr.stop(Some(&app), true);
    }

    let new_dir = download_and_install(&app, &old_dir, &download_url, &tag_name, &proxy).await?;

    let updated_settings = {
        let mut s = state.settings.lock().unwrap();
        s.engine_dir = new_dir.clone();
        save_settings(&s)?;
        s.clone()
    };

    if auto_restart || was_running {
        let mut mgr = state.proc_mgr.lock().unwrap();
        let _ = mgr.start(&app, &updated_settings);
    }

    Ok(new_dir)
}

#[tauri::command]
async fn install_local_basalt_zip(
    app: AppHandle,
    state: State<'_, AppState>,
    zip_path: String,
    auto_restart: bool,
) -> Result<String, String> {
    let (old_dir, proxy, was_running) = {
        let s = state.settings.lock().unwrap();
        let running = state.proc_mgr.lock().unwrap().is_running();
        (s.engine_dir.clone(), s.github_proxy.clone(), running)
    };

    {
        let mut mgr = state.proc_mgr.lock().unwrap();
        mgr.stop(Some(&app), true);
    }

    let new_dir = install_from_local_zip(&app, &old_dir, &zip_path, &proxy).await?;

    let updated_settings = {
        let mut s = state.settings.lock().unwrap();
        s.engine_dir = new_dir.clone();
        save_settings(&s)?;
        s.clone()
    };

    if auto_restart || was_running {
        let mut mgr = state.proc_mgr.lock().unwrap();
        let _ = mgr.start(&app, &updated_settings);
    }

    Ok(new_dir)
}

#[tauri::command]
fn sync_dsh_config(state: State<'_, AppState>) -> Result<String, String> {
    let settings = state.settings.lock().unwrap().clone();
    sync_to_dsh(&settings)
}

#[tauri::command]
async fn clear_server_cache(state: State<'_, AppState>) -> Result<String, String> {
    let port = state.settings.lock().unwrap().port;
    let url = format!("http://127.0.0.1:{}/v1/cache/clear", port);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .post(&url)
        .send()
        .await
        .map_err(|e| format!("清理缓存失败: {}", e))?;

    if resp.status().is_success() {
        Ok("已清空内存与磁盘会话缓存".into())
    } else {
        Err(format!("清理缓存返回状态 {}（需 Basalt v0.8.0+）", resp.status()))
    }
}

#[tauri::command]
async fn ping_model(state: State<'_, AppState>) -> Result<String, String> {
    let port = state.settings.lock().unwrap().port;
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", port);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let t0 = std::time::Instant::now();
    let payload = serde_json::json!({
        "model": "Qwen4-35B-A3B",
        "messages": [{"role": "user", "content": "Reply with exactly: OK"}],
        "max_tokens": 16,
        "temperature": 0.0,
        "reasoning_effort": "off"
    });

    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("连接失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("服务返回错误状态: {}", resp.status()));
    }

    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let elapsed = t0.elapsed().as_secs_f64();
    let reply = v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim();
    let tps = v["timings"]["predicted_per_second"]
        .as_f64()
        .map(|n| format!(" · {:.1} tok/s", n))
        .unwrap_or_default();

    Ok(format!("测试通过（{:.2}s{}）：{}", elapsed, tps, reply))
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "打开 Basalt Studio", true, None::<&str>)?;
    let start_item = MenuItem::with_id(app, "start", "启动模型服务", true, None::<&str>)?;
    let stop_item = MenuItem::with_id(app, "stop", "停止模型服务", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出（并停止模型）", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&show_item, &start_item, &stop_item, &quit_item])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Basalt Studio")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "start" => {
                let state = app.state::<AppState>();
                let settings = state.settings.lock().unwrap().clone();
                let mut mgr = state.proc_mgr.lock().unwrap();
                let _ = mgr.start(app, &settings);
            }
            "stop" => {
                let state = app.state::<AppState>();
                let mut mgr = state.proc_mgr.lock().unwrap();
                mgr.stop(Some(app), true);
            }
            "quit" => {
                let state = app.state::<AppState>();
                let mut mgr = state.proc_mgr.lock().unwrap();
                mgr.stop(Some(app), false);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let settings = load_settings();
    let app_state = AppState {
        settings: Mutex::new(settings),
        proc_mgr: Mutex::new(ProcessManager::new()),
        dl_cancel: Arc::new(AtomicBool::new(false)),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .setup(|app| {
            setup_tray(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let close_to_tray = app
                    .state::<AppState>()
                    .settings
                    .lock()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(true);
                if close_to_tray {
                    let _ = window.hide();
                    api.prevent_close();
                } else {
                    let state = app.state::<AppState>();
                    let mut mgr = state.proc_mgr.lock().unwrap();
                    mgr.stop(Some(app), false);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_launcher_settings,
            scan_local_models,
            get_installed_version,
            get_installed_engines,
            remove_installed_engine,
            get_curated_models,
            query_hf_models,
            start_model_download,
            cancel_model_download,
            check_studio_update,
            get_env_diagnostics,
            repair_python_env,
            get_status,
            start_basalt,
            stop_basalt,
            restart_basalt,
            get_logs,
            clear_logs,
            check_basalt_update,
            probe_github_mirrors,
            install_basalt_update,
            install_local_basalt_zip,
            sync_dsh_config,
            clear_server_cache,
            ping_model,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Basalt Studio");
}
