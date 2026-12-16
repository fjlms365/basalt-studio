use crate::config::{app_data_dir, ensure_python_env, LauncherSettings};
use futures_util::StreamExt;
use serde::Serialize;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Emitter};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_notes: String,
    pub published_at: String,
    pub download_url: String,
    pub asset_name: String,
    pub asset_size_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String,
    pub percent: u32,
    pub message: String,
}

pub fn detect_installed_version(engine_dir: &str) -> String {
    let exe = PathBuf::from(engine_dir).join("bin").join("basalt.exe");
    if exe.is_file() {
        let mut cmd = Command::new(&exe);
        cmd.arg("--version");
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            for token in text.split_whitespace() {
                if token.starts_with('v') && token.chars().nth(1).map(|c| c.is_ascii_digit()).unwrap_or(false) {
                    return token.trim_end_matches(',').to_string();
                }
                if token.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) && token.contains('.') {
                    return format!("v{}", token.trim_end_matches(','));
                }
            }
        }
    }
    // Fallback: parse from folder name like basalt-v0.7.3-windows-x64
    let lower = engine_dir.to_lowercase();
    if let Some(idx) = lower.find("basalt-v") {
        let rest = &engine_dir[idx + 7..];
        let ver: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
            .collect();
        if !ver.is_empty() {
            return ver;
        }
    }
    "unknown".to_string()
}

fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean.split('.').map(|p| {
        p.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub async fn check_update(settings: &LauncherSettings) -> Result<UpdateInfo, String> {
    let current = detect_installed_version(&settings.engine_dir);
    let client = reqwest::Client::builder()
        .user_agent("BasaltStudio/0.1")
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get("https://api.github.com/repos/jesdga95/basalt/releases/latest")
        .send()
        .await
        .map_err(|e| format!("无法连接 GitHub API: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回状态码: {}", resp.status()));
    }

    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|s| s.as_str())
        .unwrap_or("unknown")
        .to_string();
    let notes = v
        .get("body")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let published = v
        .get("published_at")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();

    let mut download_url = String::new();
    let mut asset_name = String::new();
    let mut asset_size = 0u64;

    if let Some(assets) = v.get("assets").and_then(|a| a.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|s| s.as_str()).unwrap_or("");
            if name.contains("windows-x64") && name.ends_with(".zip") {
                asset_name = name.to_string();
                download_url = a
                    .get("browser_download_url")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                asset_size = a.get("size").and_then(|n| n.as_u64()).unwrap_or(0);
                break;
            }
        }
    }

    let has_update = parse_semver(&tag) > parse_semver(&current);

    Ok(UpdateInfo {
        current_version: current,
        latest_version: tag,
        has_update,
        release_notes: notes,
        published_at: published,
        download_url,
        asset_name,
        asset_size_mb: ((asset_size as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0,
    })
}

pub async fn download_and_install(
    app: &AppHandle,
    old_engine_dir: &str,
    download_url: &str,
    tag_name: &str,
    github_proxy: &str,
) -> Result<String, String> {
    if download_url.is_empty() {
        return Err("未找到 Windows x64 安装包下载地址".into());
    }

    let final_url = if github_proxy.trim().is_empty() {
        download_url.to_string()
    } else {
        let p = github_proxy.trim().trim_end_matches('/');
        format!("{}/{}", p, download_url)
    };

    let emit = |stage: &str, percent: u32, message: String| {
        let _ = app.emit(
            "update-progress",
            UpdateProgress {
                stage: stage.into(),
                percent,
                message,
            },
        );
    };

    emit("downloading", 0, format!("正在下载 Basalt {} ...", tag_name));

    let client = reqwest::Client::builder()
        .user_agent("BasaltStudio/0.1")
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(&final_url)
        .send()
        .await
        .map_err(|e| format!("下载失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("下载返回错误状态码: {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(0);
    let tmp_dir = app_data_dir().join("downloads");
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let zip_path = tmp_dir.join(format!("basalt-{}-windows-x64.zip", tag_name));

    let mut file = fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_pct: u32 = 999;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("下载中断: {}", e))?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        downloaded += bytes.len() as u64;
        if total > 0 {
            let pct = ((downloaded as f64 / total as f64) * 75.0) as u32;
            if pct != last_pct {
                last_pct = pct;
                emit(
                    "downloading",
                    pct,
                    format!(
                        "正在下载 {:.1} / {:.1} MB",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    ),
                );
            }
        }
    }
    drop(file);

    emit("extracting", 80, "下载完成，正在解压新版本...".into());

    let engines_root = app_data_dir().join("engines");
    fs::create_dir_all(&engines_root).map_err(|e| e.to_string())?;
    let target_dir = engines_root.join(format!("basalt-{}-windows-x64", tag_name));
    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    let zip_path_clone = zip_path.clone();
    let target_clone = target_dir.clone();
    tokio::task::spawn_blocking(move || extract_zip_flattened(&zip_path_clone, &target_clone))
        .await
        .map_err(|e| e.to_string())??;

    emit("migrating", 88, "正在自动初始化新版本 Python 依赖环境 (uv sync)...".into());
    let env_target = target_dir.clone();
    tokio::task::spawn_blocking(move || ensure_python_env(&env_target))
        .await
        .map_err(|e| e.to_string())??;

    emit("migrating", 95, "正在迁移专家缓存配置与预设...".into());

    // Migrate custom expert profiles (*.prof) and .basalt-runtime if present
    let old_path = Path::new(old_engine_dir);
    let old_prof_dir = old_path.join("data").join("profiles");
    let new_prof_dir = target_dir.join("data").join("profiles");
    if old_prof_dir.is_dir() && new_prof_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&old_prof_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.contains("deepseek") || name.contains("studio") {
                        let _ = fs::copy(&p, new_prof_dir.join(name));
                    }
                }
            }
        }
    }

    let _ = fs::remove_file(&zip_path);
    emit("done", 100, format!("已成功更新至 Basalt {}！", tag_name));

    Ok(target_dir.to_string_lossy().to_string())
}

fn extract_zip_flattened(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("ZIP 损坏: {}", e))?;

    // Check if all entries share a single top-level directory
    let mut top_prefix: Option<String> = None;
    let mut all_shared = true;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name();
        if let Some(first) = name.split('/').next() {
            match &top_prefix {
                None => top_prefix = Some(format!("{}/", first)),
                Some(p) if !name.starts_with(p.as_str()) => {
                    all_shared = false;
                    break;
                }
                _ => {}
            }
        }
    }
    let strip = if all_shared { top_prefix } else { None };

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let raw_name = entry.name().to_string();
        let rel_name = match &strip {
            Some(p) => raw_name.strip_prefix(p.as_str()).unwrap_or(&raw_name),
            None => &raw_name,
        };
        if rel_name.is_empty() {
            continue;
        }
        let out_path = dest.join(rel_name);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
