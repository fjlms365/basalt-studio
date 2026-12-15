use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherSettings {
    pub engine_dir: String,
    pub model_path: String,
    pub port: u16,
    pub max_context: u32,
    pub kv: String,
    pub max_running: u32,
    pub vision: bool,
    pub disk_cache_mib: u32,
    pub disk_cache_min_free_mib: u32,
    pub ram_reserve_mib: u32,
    pub resident_budget_gib: u32,
    pub open_browser_on_start: bool,
    pub github_proxy: String,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
}

impl Default for LauncherSettings {
    fn default() -> Self {
        let user_profile = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
        let local_app = std::env::var("LOCALAPPDATA")
            .unwrap_or_else(|_| format!("{}\\AppData\\Local", user_profile));

        let default_engine = format!("{}\\Basalt", local_app);
        let default_model = format!("{}\\Basalt\\models\\Qwen4-35B-A3B-NVFP4.basalt", local_app);

        Self {
            engine_dir: default_engine,
            model_path: default_model,
            port: 8080,
            max_context: 524288,
            kv: "nvfp4".to_string(),
            max_running: 4,
            vision: true,
            disk_cache_mib: 16384,
            disk_cache_min_free_mib: 1024,
            ram_reserve_mib: 512,
            resident_budget_gib: 8,
            open_browser_on_start: false,
            github_proxy: String::new(),
            close_to_tray: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub name: String,
    pub path: String,
    pub size_gb: f64,
}

pub fn app_data_dir() -> PathBuf {
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(local_app).join("BasaltStudio");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn load_settings() -> LauncherSettings {
    let path = settings_path();
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(cfg) = serde_json::from_str::<LauncherSettings>(&text) {
            return cfg;
        }
    }
    let def = LauncherSettings::default();
    let _ = save_settings(&def);
    def
}

pub fn save_settings(settings: &LauncherSettings) -> Result<(), String> {
    let path = settings_path();
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("无法保存设置: {}", e))?;
    Ok(())
}

/// Write basalt_config.json into engine_dir using validated Basalt v2 schema.
pub fn write_basalt_config(settings: &LauncherSettings) -> Result<PathBuf, String> {
    let engine_path = PathBuf::from(&settings.engine_dir);
    if !engine_path.exists() {
        return Err(format!("Basalt 引擎目录不存在: {}", settings.engine_dir));
    }

    let model_norm = settings.model_path.replace('\\', "/");
    let mut model_entry = serde_json::Map::new();
    model_entry.insert("model".into(), json!(model_norm));
    model_entry.insert("kv".into(), json!(settings.kv));
    model_entry.insert("max-running".into(), json!(settings.max_running.clamp(1, 64)));
    if settings.vision {
        model_entry.insert("vision".into(), json!("dynamic"));
    }

    let mut engine_obj = serde_json::Map::new();
    engine_obj.insert("max-context".into(), json!(settings.max_context));
    engine_obj.insert("fit-max-tokens".into(), json!(true));
    engine_obj.insert("ram-reserve-mib".into(), json!(settings.ram_reserve_mib));
    engine_obj.insert("resident-budget-gib".into(), json!(settings.resident_budget_gib));
    if settings.disk_cache_mib > 0 {
        engine_obj.insert("conversation-cache-disk-mib".into(), json!(settings.disk_cache_mib));
        engine_obj.insert(
            "conversation-cache-min-free-mib".into(),
            json!(settings.disk_cache_min_free_mib),
        );
    }
    engine_obj.insert(
        "expert-profile-save".into(),
        json!("data/profiles/qwen4-studio.prof"),
    );

    let cfg = json!({
        "version": 2,
        "models": [ serde_json::Value::Object(model_entry) ],
        "engine": serde_json::Value::Object(engine_obj),
        "server": {
            "port": settings.port,
            "open": settings.open_browser_on_start
        }
    });

    let out_path = engine_path.join("basalt_config.json");
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    fs::write(&out_path, text).map_err(|e| format!("写入 basalt_config.json 失败: {}", e))?;
    Ok(out_path)
}

/// Find Basalt's bundled `.basalt-runtime` Python 3.12+ interpreter if present.
pub fn find_basalt_python(engine_dir: &Path) -> Option<PathBuf> {
    let runtime_dir = engine_dir.join(".basalt-runtime");
    if runtime_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&runtime_dir) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("Scripts").join("python.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let venv_py = engine_dir.join(".venv").join("Scripts").join("python.exe");
    if venv_py.is_file() {
        return Some(venv_py);
    }
    None
}

pub fn scan_models(settings: &LauncherSettings) -> Vec<ModelInfo> {
    let mut dirs = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local_app).join("Basalt").join("models"));
    }
    let engine_path = PathBuf::from(&settings.engine_dir);
    dirs.push(engine_path.join("models"));
    if let Some(parent) = Path::new(&settings.model_path).parent() {
        dirs.push(parent.to_path_buf());
    }

    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();

    for dir in dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("basalt") {
                    let norm = path.to_string_lossy().to_string();
                    let key = norm.to_lowercase();
                    if seen.insert(key) {
                        let size_gb = entry
                            .metadata()
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                            .unwrap_or(0.0);
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| norm.clone());
                        results.push(ModelInfo {
                            name,
                            path: norm,
                            size_gb: (size_gb * 100.0).round() / 100.0,
                        });
                    }
                }
            }
        }
    }

    results
}

/// Sync contextWindow, port, and vision input to DeepSeek Harness desktop config if present.
pub fn sync_to_dsh(settings: &LauncherSettings) -> Result<String, String> {
    let user_profile = std::env::var("USERPROFILE").map_err(|e| e.to_string())?;
    let dsh_cfg = PathBuf::from(user_profile)
        .join(".dsh")
        .join("profiles")
        .join("desktop")
        .join("cordis.patch.yml");
    if !dsh_cfg.is_file() {
        return Err("未找到 DeepSeek Harness 配置文件 (~/.dsh/profiles/desktop/cordis.patch.yml)".into());
    }

    let content = fs::read_to_string(&dsh_cfg).map_err(|e| e.to_string())?;
    let start_marker = "# <<< basalt-local >>>";
    let end_marker = "# >>> basalt-local >>>";

    let input_val = if settings.vision {
        "[ text, image ]"
    } else {
        "[ text ]"
    };

    let new_block = format!(
        "{}\n- id: llm-pi-ai\n  name: \"@deepseek-ai/dsh-llm-pi-ai\"\n  config:\n    providers:\n      basalt:\n        displayName: Basalt 本地 (Qwen4-35B-A3B)\n        api: openai-completions\n        baseURL: http://127.0.0.1:{}/v1\n        apiKeyEnv: BASALT_API_KEY\n        models:\n          - id: Qwen4-35B-A3B\n            name: Qwen4-35B-A3B · Basalt\n            contextWindow: {}\n            maxTokens: 32768\n            input: {}\n\n{}",
        start_marker, settings.port, settings.max_context, input_val, end_marker
    );

    let updated = if let (Some(s), Some(e)) = (content.find(start_marker), content.find(end_marker)) {
        let mut out = String::new();
        out.push_str(&content[..s]);
        out.push_str(&new_block);
        out.push_str(&content[e + end_marker.len()..]);
        out
    } else {
        format!("{}\n\n{}\n", content.trim_end(), new_block)
    };

    fs::write(&dsh_cfg, updated).map_err(|e| format!("写入 DSH 配置失败: {}", e))?;
    Ok("已同步到 DeepSeek Harness，重启 DSH 桌面端即可生效".into())
}
