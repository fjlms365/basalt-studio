use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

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

/// Find Basalt's bundled `.venv` or `.basalt-runtime` Python 3.12+ interpreter if present.
pub fn find_basalt_python(engine_dir: &Path) -> Option<PathBuf> {
    let venv_py = engine_dir.join(".venv").join("Scripts").join("python.exe");
    if venv_py.is_file() {
        return Some(venv_py);
    }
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
    None
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvDiagnostics {
    pub engine_exists: bool,
    pub model_exists: bool,
    pub venv_ready: bool,
    pub venv_python: Option<String>,
    pub uv_ready: bool,
    pub uv_path: Option<String>,
}

pub fn check_env_diagnostics(settings: &LauncherSettings) -> EnvDiagnostics {
    let engine_dir = PathBuf::from(&settings.engine_dir);
    let engine_exists = engine_dir.join("bin").join("basalt.exe").is_file();
    let model_exists = PathBuf::from(&settings.model_path).is_file();
    let venv_py = find_basalt_python(&engine_dir);
    let uv = find_uv_executable();

    EnvDiagnostics {
        engine_exists,
        model_exists,
        venv_ready: venv_py.is_some(),
        venv_python: venv_py.map(|p| p.to_string_lossy().to_string()),
        uv_ready: uv.is_some(),
        uv_path: uv.map(|p| p.to_string_lossy().to_string()),
    }
}

fn find_uv_executable() -> Option<PathBuf> {
    // 1. Check Studio's own bootstrapped uv.exe first (works on any machine)
    let studio_uv = app_data_dir().join("bin").join("uv.exe");
    if studio_uv.is_file() {
        return Some(studio_uv);
    }

    // 2. Try PATH
    let mut probe = Command::new("uv");
    probe.arg("--version");
    #[cfg(windows)]
    probe.creation_flags(CREATE_NO_WINDOW);
    if probe.output().map(|o| o.status.success()).unwrap_or(false) {
        return Some(PathBuf::from("uv"));
    }

    // 3. Check common Windows install locations for uv
    let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let candidates = [
        format!("{}\\.local\\bin\\uv.exe", user_profile),
        format!("{}\\.cargo\\bin\\uv.exe", user_profile),
        format!("{}\\Programs\\Python\\Python313\\Scripts\\uv.exe", local_app),
        format!("{}\\Programs\\Python\\Python312\\Scripts\\uv.exe", local_app),
        format!("{}\\Programs\\Python\\Python311\\Scripts\\uv.exe", local_app),
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Download standalone uv.exe into %LOCALAPPDATA%\BasaltStudio\bin\uv.exe if not installed on the user's PC.
pub async fn ensure_uv_available(github_proxy: &str) -> Result<PathBuf, String> {
    if let Some(uv) = find_uv_executable() {
        return Ok(uv);
    }

    let raw_url = "https://github.com/astral-sh/uv/releases/latest/download/uv-x86_64-pc-windows-msvc.zip";
    let url = if github_proxy.trim().is_empty() {
        raw_url.to_string()
    } else {
        format!("{}/{}", github_proxy.trim().trim_end_matches('/'), raw_url)
    };

    let client = crate::updater::build_http_client(180, github_proxy.trim().is_empty())?;

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("自动下载 uv 失败（可尝试在自动更新页填写 GitHub 加速前缀）: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("下载 uv 返回错误状态码: {}", resp.status()));
    }

    let bytes = resp.bytes().await.map_err(|e| format!("读取 uv 安装包失败: {}", e))?;
    let bin_dir = app_data_dir().join("bin");
    fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let uv_dst = bin_dir.join("uv.exe");

    let uv_dst_clone = uv_dst.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let reader = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("uv.zip 损坏: {}", e))?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.name().ends_with("uv.exe") {
                let mut out = fs::File::create(&uv_dst_clone).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
        Err("uv 安装包中未找到 uv.exe".into())
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(uv_dst)
}

/// Ensure the Basalt engine directory has an isolated `.venv` with all dependencies installed,
/// automatically bootstrapping standalone `uv` + isolated Python if the user has neither installed.
pub async fn ensure_python_env_async(
    engine_dir: &Path,
    github_proxy: &str,
    force_rebuild: bool,
) -> Result<PathBuf, String> {
    if !force_rebuild {
        if let Some(py) = find_basalt_python(engine_dir) {
            return Ok(py);
        }
    } else {
        let venv_dir = engine_dir.join(".venv");
        if venv_dir.is_dir() {
            let _ = fs::remove_dir_all(&venv_dir);
        }
    }

    let uv = ensure_uv_available(github_proxy).await?;
    let engine_owned = engine_dir.to_path_buf();
    let use_cn_pypi = !github_proxy.trim().is_empty();

    tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let has_pyproject = engine_owned.join("pyproject.toml").is_file();
        let has_lock = engine_owned.join("uv.lock").is_file();
        let has_req = engine_owned.join("requirements.txt").is_file();

        if has_pyproject {
            let mut cmd = Command::new(&uv);
            cmd.current_dir(&engine_owned);
            if use_cn_pypi {
                cmd.env("UV_DEFAULT_INDEX", "https://pypi.tuna.tsinghua.edu.cn/simple");
            }
            if has_lock {
                cmd.args(["sync", "--locked"]);
            } else {
                cmd.args(["sync"]);
            }
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let out = cmd.output().map_err(|e| format!("执行 uv sync 失败: {}", e))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!("uv sync 失败: {}", err.trim()));
            }
        } else if has_req {
            let mut v = Command::new(&uv);
            v.current_dir(&engine_owned).args(["venv", ".venv", "--python", ">=3.12"]);
            #[cfg(windows)]
            v.creation_flags(CREATE_NO_WINDOW);
            let _ = v.output();

            let mut inst = Command::new(&uv);
            inst.current_dir(&engine_owned).args([
                "pip",
                "install",
                "--python",
                ".venv\\Scripts\\python.exe",
                "-r",
                "requirements.txt",
            ]);
            #[cfg(windows)]
            inst.creation_flags(CREATE_NO_WINDOW);
            let out = inst.output().map_err(|e| format!("uv pip install 失败: {}", e))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!("uv pip install 失败: {}", err.trim()));
            }
        } else {
            return Err("引擎目录中既没有 pyproject.toml 也没有 requirements.txt".into());
        }

        find_basalt_python(&engine_owned)
            .ok_or_else(|| "Python 虚拟环境创建后仍未找到 .venv\\Scripts\\python.exe".into())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledEngine {
    pub name: String,
    pub path: String,
    pub version: String,
    pub size_mb: u64,
    pub is_active: bool,
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                total += dir_size_bytes(&p);
            } else if let Ok(m) = e.metadata() {
                total += m.len();
            }
        }
    }
    total
}

pub fn list_installed_engines(settings: &LauncherSettings) -> Vec<InstalledEngine> {
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let active_lower = settings.engine_dir.to_lowercase();

    let mut dirs = Vec::new();
    let engines_root = app_data_dir().join("engines");
    if let Ok(entries) = fs::read_dir(&engines_root) {
        for e in entries.flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            }
        }
    }
    let cur = PathBuf::from(&settings.engine_dir);
    if cur.is_dir() {
        dirs.push(cur);
    }

    for d in dirs {
        let p_str = d.to_string_lossy().to_string();
        let key = p_str.to_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        let name = d
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p_str.clone());
        let ver = crate::updater::detect_installed_version(&p_str);
        let size_mb = dir_size_bytes(&d) / (1024 * 1024);
        results.push(InstalledEngine {
            name,
            path: p_str,
            version: ver,
            size_mb,
            is_active: key == active_lower,
        });
    }

    results.sort_by(|a, b| b.is_active.cmp(&a.is_active).then_with(|| b.name.cmp(&a.name)));
    results
}

pub fn delete_engine_dir(settings: &LauncherSettings, target_path: &str) -> Result<(), String> {
    if target_path.eq_ignore_ascii_case(&settings.engine_dir) {
        return Err("不能删除当前正在使用的引擎版本，请先切换到其他版本".into());
    }
    let engines_root = app_data_dir().join("engines");
    let target = PathBuf::from(target_path);
    if !target.starts_with(&engines_root) {
        return Err("出于安全考虑，仅支持一键删除 BasaltStudio\\engines 内的托管版本".into());
    }
    fs::remove_dir_all(&target).map_err(|e| format!("删除目录失败: {}", e))?;
    Ok(())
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
        "{}\n- id: llm-pi-ai\n  name: \"@deepseek-ai/dsh-llm-pi-ai\"\n  config:\n    providers:\n      basalt:\n        displayName: Basalt 本地 (Qwen4-35B-A3B)\n        api: openai-completions\n        baseURL: http://127.0.0.1:{}/v1\n        apiKeyEnv: BASALT_API_KEY\n        models:\n          - id: Qwen4-35B-A3B\n            name: Qwen4-35B-A3B · Basalt\n            contextWindow: {}\n            maxTokens: 32768\n            input: {}\n            reasoningEfforts:\n              off: none\n              low: low\n              medium: medium\n              high: high\n              xhigh: xhigh\n              max: max\n\n{}",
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
