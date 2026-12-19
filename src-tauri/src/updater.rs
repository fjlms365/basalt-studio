use crate::config::{app_data_dir, ensure_python_env_async, LauncherSettings};
use futures_util::StreamExt;
use serde::Serialize;
use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const PARALLEL_CHUNKS: u64 = 8;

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorResult {
    pub label: String,
    pub prefix: String,
    pub latency_ms: Option<u64>,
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
                if token.starts_with('v')
                    && token.chars().nth(1).map(|c| c.is_ascii_digit()).unwrap_or(false)
                {
                    return token.trim_end_matches(',').to_string();
                }
                if token.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
                    && token.contains('.')
                {
                    return format!("v{}", token.trim_end_matches(','));
                }
            }
        }
    }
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
        .user_agent("BasaltStudio/0.4")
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

/// Race common GitHub mirrors + direct connection and return sorted latencies.
pub async fn probe_mirrors() -> Vec<MirrorResult> {
    let candidates = [
        ("直连 GitHub", ""),
        ("gh-proxy.com", "https://gh-proxy.com"),
        ("ghfast.top", "https://ghfast.top"),
        ("ghproxy.net", "https://ghproxy.net"),
        ("v6.gh-proxy.com", "https://v6.gh-proxy.com"),
    ];

    let test_target = "https://github.com/jesdga95/basalt/raw/main/LICENSE";
    let mut handles = Vec::new();

    for (label, prefix) in candidates {
        let label_s = label.to_string();
        let prefix_s = prefix.to_string();
        let url = if prefix.is_empty() {
            test_target.to_string()
        } else {
            format!("{}/{}", prefix, test_target)
        };
        handles.push(tokio::spawn(async move {
            let client = reqwest::Client::builder()
                .user_agent("BasaltStudio/0.4")
                .timeout(std::time::Duration::from_secs(4))
                .build();
            let latency_ms = match client {
                Ok(c) => {
                    let t0 = Instant::now();
                    match c.get(&url).send().await {
                        Ok(r) if r.status().is_success() => Some(t0.elapsed().as_millis() as u64),
                        _ => None,
                    }
                }
                Err(_) => None,
            };
            MirrorResult {
                label: label_s,
                prefix: prefix_s,
                latency_ms,
            }
        }));
    }

    let mut results = Vec::new();
    for h in handles {
        if let Ok(r) = h.await {
            results.push(r);
        }
    }
    results.sort_by_key(|r| r.latency_ms.unwrap_or(u64::MAX));
    results
}

fn apply_proxy(url: &str, github_proxy: &str) -> String {
    if github_proxy.trim().is_empty() {
        url.to_string()
    } else {
        format!("{}/{}", github_proxy.trim().trim_end_matches('/'), url)
    }
}

async fn download_parallel(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    zip_path: &Path,
    total: u64,
) -> Result<(), String> {
    // Pre-allocate destination file
    {
        let f = fs::File::create(zip_path).map_err(|e| e.to_string())?;
        f.set_len(total).map_err(|e| e.to_string())?;
    }

    let file = Arc::new(Mutex::new(
        fs::OpenOptions::new()
            .write(true)
            .open(zip_path)
            .map_err(|e| e.to_string())?,
    ));
    let downloaded = Arc::new(AtomicU64::new(0));
    let start_time = Instant::now();

    // Progress reporter task
    let done_flag = Arc::new(AtomicU64::new(0));
    let dl_reporter = Arc::clone(&downloaded);
    let flag_reporter = Arc::clone(&done_flag);
    let app_reporter = app.clone();
    let reporter = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(250));
        while flag_reporter.load(Ordering::Relaxed) == 0 {
            interval.tick().await;
            let dl = dl_reporter.load(Ordering::Relaxed);
            let elapsed = start_time.elapsed().as_secs_f64().max(0.1);
            let speed_mb = (dl as f64 / 1_048_576.0) / elapsed;
            let pct = ((dl as f64 / total as f64) * 75.0).min(75.0) as u32;
            let _ = app_reporter.emit(
                "update-progress",
                UpdateProgress {
                    stage: "downloading".into(),
                    percent: pct,
                    message: format!(
                        "8 线程高速下载：{:.1} / {:.1} MB · {:.1} MB/s",
                        dl as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0,
                        speed_mb
                    ),
                },
            );
        }
    });

    let chunk_size = total.div_ceil(PARALLEL_CHUNKS);
    let mut tasks = Vec::new();

    for i in 0..PARALLEL_CHUNKS {
        let start = i * chunk_size;
        if start >= total {
            break;
        }
        let end = ((i + 1) * chunk_size - 1).min(total - 1);
        let client_c = client.clone();
        let url_c = url.to_string();
        let file_c = Arc::clone(&file);
        let dl_c = Arc::clone(&downloaded);

        tasks.push(tokio::spawn(async move {
            let range_hdr = format!("bytes={}-{}", start, end);
            let resp = client_c
                .get(&url_c)
                .header(reqwest::header::RANGE, range_hdr)
                .send()
                .await
                .map_err(|e| format!("分片 {} 下载失败: {}", i, e))?;

            if !(resp.status().is_success() || resp.status() == reqwest::StatusCode::PARTIAL_CONTENT) {
                return Err(format!("分片 {} 状态码异常: {}", i, resp.status()));
            }

            let mut offset = start;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let bytes = chunk.map_err(|e| format!("分片 {} 中断: {}", i, e))?;
                {
                    let mut f = file_c.lock().map_err(|_| "文件锁异常".to_string())?;
                    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
                    f.write_all(&bytes).map_err(|e| e.to_string())?;
                }
                let n = bytes.len() as u64;
                offset += n;
                dl_c.fetch_add(n, Ordering::Relaxed);
            }
            Ok::<(), String>(())
        }));
    }

    let mut first_err: Option<String> = None;
    for t in tasks {
        match t.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }

    done_flag.store(1, Ordering::Relaxed);
    let _ = reporter.await;

    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(())
}

async fn download_single(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    zip_path: &Path,
) -> Result<(), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("下载失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("下载返回错误状态码: {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(0);
    let mut file = fs::File::create(zip_path).map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let start_time = Instant::now();
    let mut last_emit = Instant::now();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("下载中断: {}", e))?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        downloaded += bytes.len() as u64;
        if last_emit.elapsed().as_millis() >= 250 {
            last_emit = Instant::now();
            let elapsed = start_time.elapsed().as_secs_f64().max(0.1);
            let speed_mb = (downloaded as f64 / 1_048_576.0) / elapsed;
            let pct = if total > 0 {
                ((downloaded as f64 / total as f64) * 75.0) as u32
            } else {
                35
            };
            let _ = app.emit(
                "update-progress",
                UpdateProgress {
                    stage: "downloading".into(),
                    percent: pct,
                    message: format!(
                        "正在下载 {:.1} / {:.1} MB · {:.1} MB/s",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0,
                        speed_mb
                    ),
                },
            );
        }
    }
    Ok(())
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

    let final_url = apply_proxy(download_url, github_proxy);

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

    emit("downloading", 0, format!("正在连接并探测分片加速 ({})...", tag_name));

    let client = reqwest::Client::builder()
        .user_agent("BasaltStudio/0.4")
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())?;

    let tmp_dir = app_data_dir().join("downloads");
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let zip_path = tmp_dir.join(format!("basalt-{}-windows-x64.zip", tag_name));

    // Probe HEAD for Content-Length & Range support (follow redirects so we hit final CDN URL!)
    let mut use_parallel = false;
    let mut total_size = 0u64;
    let mut resolved_url = final_url.clone();

    if let Ok(head) = client.head(&final_url).send().await {
        if head.status().is_success() {
            resolved_url = head.url().to_string();
            let supports_range = head
                .headers()
                .get(reqwest::header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.eq_ignore_ascii_case("bytes"))
                .unwrap_or(false);
            let len = head
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            if supports_range && len > 4 * 1024 * 1024 {
                use_parallel = true;
                total_size = len;
            }
        }
    }

    if use_parallel {
        if let Err(_e) = download_parallel(app, &client, &resolved_url, &zip_path, total_size).await {
            // Fallback to single stream cleanly if any proxy rejects Range requests
            emit("downloading", 5, "分片模式被镜像拒绝，自动切回单流下载...".into());
            download_single(app, &client, &final_url, &zip_path).await?;
        }
    } else {
        download_single(app, &client, &final_url, &zip_path).await?;
    }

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

    emit("migrating", 88, "正在自动初始化独立 Python 环境 (uv sync)...".into());
    ensure_python_env_async(&target_dir, github_proxy, false).await?;

    emit("migrating", 95, "正在迁移专家缓存配置与预设...".into());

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
