use crate::config::{app_data_dir, ensure_python_env_async, LauncherSettings};
use futures_util::StreamExt;
use serde::Serialize;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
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

const PARALLEL_CHUNKS: u64 = 4;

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

/// Detect active Windows system HTTP proxy (e.g., Clash/v2rayN on 127.0.0.1:7890).
pub fn detect_windows_proxy() -> Option<String> {
    #[cfg(windows)]
    {
        let mut c1 = Command::new("reg");
        c1.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            "/v",
            "ProxyEnable",
        ]);
        c1.creation_flags(CREATE_NO_WINDOW);
        let out1 = c1.output().ok()?;
        let s1 = String::from_utf8_lossy(&out1.stdout);
        if !s1.contains("0x1") {
            return None;
        }

        let mut c2 = Command::new("reg");
        c2.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            "/v",
            "ProxyServer",
        ]);
        c2.creation_flags(CREATE_NO_WINDOW);
        let out2 = c2.output().ok()?;
        let s2 = String::from_utf8_lossy(&out2.stdout);
        for line in s2.lines() {
            if line.contains("ProxyServer") {
                if let Some(val) = line.split_whitespace().last() {
                    let v = val.trim();
                    if v.is_empty() {
                        return None;
                    }
                    // Handle "http=127.0.0.1:7890;https=..." or plain "127.0.0.1:7890"
                    let addr = if v.contains('=') {
                        v.split(';')
                            .find_map(|part| {
                                let part = part.trim();
                                part.strip_prefix("https=").or_else(|| part.strip_prefix("http="))
                            })
                            .unwrap_or(v)
                    } else {
                        v
                    };
                    if addr.starts_with("http://") || addr.starts_with("https://") || addr.starts_with("socks") {
                        return Some(addr.to_string());
                    } else {
                        return Some(format!("http://{}", addr));
                    }
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn build_http_client(timeout_secs: u64, use_system_proxy: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent("BasaltStudio/0.4.1")
        .connect_timeout(std::time::Duration::from_secs(12))
        .timeout(std::time::Duration::from_secs(timeout_secs));

    if use_system_proxy {
        if let Some(proxy_url) = detect_windows_proxy() {
            if let Ok(p) = reqwest::Proxy::all(&proxy_url) {
                builder = builder.proxy(p);
            }
        }
    } else {
        builder = builder.no_proxy();
    }

    builder.build().map_err(|e| e.to_string())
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

async fn check_update_via_web_redirect(
    current: &str,
    github_proxy: &str,
) -> Result<UpdateInfo, String> {
    let raw_latest = "https://github.com/jesdga95/basalt/releases/latest";
    let use_mirror = !github_proxy.trim().is_empty();
    let client = build_http_client(15, !use_mirror)?;

    // Try direct (with system proxy) first, then mirror if configured
    let mut final_url = String::new();
    let urls = if use_mirror {
        vec![apply_proxy(raw_latest, github_proxy), raw_latest.to_string()]
    } else {
        vec![raw_latest.to_string()]
    };

    for u in urls {
        if let Ok(resp) = client.get(&u).send().await {
            if resp.status().is_success() {
                final_url = resp.url().to_string();
                if final_url.contains("/releases/tag/") {
                    break;
                }
            }
        }
    }

    let tag = final_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.split(&['?', '#', '/'][..]).next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub API 限流 (403) 且无法通过网页重定向获取最新版本号，请稍后重试或切换网络".to_string())?;

    let asset_name = format!("basalt-{}-windows-x64.zip", tag);
    let download_url = format!(
        "https://github.com/jesdga95/basalt/releases/download/{}/{}",
        tag, asset_name
    );
    let has_update = parse_semver(&tag) > parse_semver(current);

    Ok(UpdateInfo {
        current_version: current.to_string(),
        latest_version: tag,
        has_update,
        release_notes: "（GitHub API 匿名限流，已自动通过免限流通道获取最新版本；点击一键更新即可正常下载安装）".to_string(),
        published_at: String::new(),
        download_url,
        asset_name,
        asset_size_mb: 0.0,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
}

pub async fn check_studio_self_update(github_proxy: &str) -> Result<StudioUpdateInfo, String> {
    let current = format!("v{}", env!("CARGO_PKG_VERSION"));
    let client = build_http_client(12, true)?;
    let mut latest = String::new();

    if let Ok(resp) = client
        .get("https://api.github.com/repos/fjlms365/basalt-studio/releases/latest")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                if let Some(tag) = v.get("tag_name").and_then(|s| s.as_str()) {
                    latest = tag.to_string();
                }
            }
        }
    }

    if latest.is_empty() {
        let raw_latest = "https://github.com/fjlms365/basalt-studio/releases/latest";
        let use_mirror = !github_proxy.trim().is_empty();
        let c2 = build_http_client(12, !use_mirror)?;
        let u = if use_mirror {
            apply_proxy(raw_latest, github_proxy)
        } else {
            raw_latest.to_string()
        };
        if let Ok(r) = c2.get(&u).send().await {
            if let Some(tag) = r
                .url()
                .as_str()
                .split("/releases/tag/")
                .nth(1)
                .map(|s| s.split(&['?', '#', '/'][..]).next().unwrap_or("").trim())
            {
                if !tag.is_empty() {
                    latest = tag.to_string();
                }
            }
        }
    }

    if latest.is_empty() {
        return Err("暂时无法获取 Basalt Studio 最新版本".into());
    }

    let has_update = parse_semver(&latest) > parse_semver(&current);
    let release_url = format!("https://github.com/fjlms365/basalt-studio/releases/tag/{}", latest);

    Ok(StudioUpdateInfo {
        current_version: current,
        latest_version: latest,
        has_update,
        release_url,
    })
}

pub async fn check_update(settings: &LauncherSettings) -> Result<UpdateInfo, String> {
    let current = detect_installed_version(&settings.engine_dir);
    let client = build_http_client(15, true)?;

    let api_res = client
        .get("https://api.github.com/repos/jesdga95/basalt/releases/latest")
        .send()
        .await;

    let resp = match api_res {
        Ok(r) if r.status().is_success() => r,
        _ => {
            // Fallback seamlessly to rate-limit-free GitHub web redirect on 403/429/network error
            return check_update_via_web_redirect(&current, &settings.github_proxy).await;
        }
    };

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

/// Race common GitHub mirrors + direct (with system proxy if enabled) against a real Release file header.
pub async fn probe_mirrors() -> Vec<MirrorResult> {
    let candidates = [
        ("直连 GitHub（自动走系统代理）", ""),
        ("gh-proxy.com", "https://gh-proxy.com"),
        ("gh-proxy.org", "https://gh-proxy.org"),
    ];

    let test_target = "https://github.com/jesdga95/basalt/raw/main/LICENSE";
    let mut handles = Vec::new();

    for (label, prefix) in candidates {
        let label_s = label.to_string();
        let prefix_s = prefix.to_string();
        let use_sys_proxy = prefix.is_empty();
        let url = if prefix.is_empty() {
            test_target.to_string()
        } else {
            format!("{}/{}", prefix, test_target)
        };
        handles.push(tokio::spawn(async move {
            let client = build_http_client(4, use_sys_proxy);
            let latency_ms = match client {
                Ok(c) => {
                    let t0 = Instant::now();
                    match c.get(&url).send().await {
                        Ok(r) if r.status().is_success() => {
                            let body = r.text().await.unwrap_or_default();
                            // Ensure the mirror actually returned the MIT LICENSE, not an HTML error page
                            if body.contains("MIT License") {
                                Some(t0.elapsed().as_millis() as u64)
                            } else {
                                None
                            }
                        }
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

fn verify_zip_header(zip_path: &Path, expected_size: Option<u64>) -> Result<(), String> {
    let meta = fs::metadata(zip_path).map_err(|e| format!("无法读取下载文件: {}", e))?;
    if meta.len() < 1024 {
        return Err("下载文件过小，镜像可能返回了错误页面".into());
    }
    if let Some(exp) = expected_size {
        if exp > 0 && meta.len() != exp {
            return Err(format!(
                "文件大小不完整（实收 {} 字节，预期 {} 字节），下载可能被中断",
                meta.len(),
                exp
            ));
        }
    }
    let mut f = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != b"PK\x03\x04" {
        return Err("下载内容不是有效的 ZIP 压缩包（加速镜像可能返回了限流/网页提示，请切换其他线路或开启代理重试）".into());
    }
    Ok(())
}

async fn download_parallel(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    zip_path: &Path,
    total: u64,
) -> Result<(), String> {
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
                        "4 线程并发下载：{:.1} / {:.1} MB · {:.2} MB/s",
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
        let expected_len = end - start + 1;
        let client_c = client.clone();
        let url_c = url.to_string();
        let file_c = Arc::clone(&file);
        let dl_c = Arc::clone(&downloaded);

        tasks.push(tokio::spawn(async move {
            let mut last_err = String::new();
            for attempt in 0..3 {
                let range_hdr = format!("bytes={}-{}", start, end);
                let resp = match client_c
                    .get(&url_c)
                    .header(reqwest::header::RANGE, range_hdr)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        last_err = format!("分片 {} 网络错误: {}", i, e);
                        continue;
                    }
                };

                // STRICT: MUST be 206 Partial Content! If server returns 200 OK, it ignored Range!
                if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                    return Err(format!("NO_RANGE: 服务器返回 {} 而非 206", resp.status()));
                }

                let mut offset = start;
                let mut written_this_attempt: u64 = 0;
                let mut stream = resp.bytes_stream();
                let mut stream_err = None;

                while let Some(chunk) = stream.next().await {
                    match chunk {
                        Ok(bytes) => {
                            let n = bytes.len() as u64;
                            if written_this_attempt + n > expected_len {
                                stream_err = Some("分片超出预期长度".to_string());
                                break;
                            }
                            {
                                let mut f = file_c.lock().map_err(|_| "文件锁异常".to_string())?;
                                f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
                                f.write_all(&bytes).map_err(|e| e.to_string())?;
                            }
                            offset += n;
                            written_this_attempt += n;
                            dl_c.fetch_add(n, Ordering::Relaxed);
                        }
                        Err(e) => {
                            stream_err = Some(format!("分片 {} 中断: {}", i, e));
                            break;
                        }
                    }
                }

                if stream_err.is_none() && written_this_attempt == expected_len {
                    return Ok(());
                }

                // Roll back progress counter for this failed attempt before retrying
                dl_c.fetch_sub(written_this_attempt, Ordering::Relaxed);
                last_err = stream_err.unwrap_or_else(|| {
                    format!(
                        "分片 {} 不完整（{} / {}）",
                        i, written_this_attempt, expected_len
                    )
                });
                if attempt < 2 {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                }
            }
            Err(last_err)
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
        let _ = fs::remove_file(zip_path);
        return Err(err);
    }

    verify_zip_header(zip_path, Some(total))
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
                        "正在下载 {:.1} / {:.1} MB · {:.2} MB/s",
                        downloaded as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0,
                        speed_mb
                    ),
                },
            );
        }
    }
    drop(file);

    verify_zip_header(zip_path, if total > 0 { Some(total) } else { None })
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

    let using_mirror = !github_proxy.trim().is_empty();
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

    emit("downloading", 0, format!("正在连接并检测分片支持 ({})...", tag_name));

    // Direct GitHub automatically uses Windows system proxy (e.g. Clash/VPN); domestic mirrors bypass proxy
    let client = build_http_client(600, !using_mirror)?;

    let tmp_dir = app_data_dir().join("downloads");
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let zip_path = tmp_dir.join(format!("basalt-{}-windows-x64.zip", tag_name));
    let _ = fs::remove_file(&zip_path);

    // Probe with a tiny 1-byte Range GET (more reliable than HEAD, proves 206 support & ZIP magic!)
    let mut use_parallel = false;
    let mut total_size = 0u64;

    if let Ok(probe) = client
        .get(&final_url)
        .header(reqwest::header::RANGE, "bytes=0-3")
        .send()
        .await
    {
        if probe.status() == reqwest::StatusCode::PARTIAL_CONTENT {
            if let Some(cr) = probe
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
            {
                if let Some(total_str) = cr.split('/').nth(1) {
                    if let Ok(len) = total_str.trim().parse::<u64>() {
                        if let Ok(magic) = probe.bytes().await {
                            if magic.len() >= 4 && &magic[0..4] == b"PK\x03\x04" && len > 4 * 1024 * 1024 {
                                use_parallel = true;
                                total_size = len;
                            }
                        }
                    }
                }
            }
        }
    }

    if use_parallel {
        if let Err(e) = download_parallel(app, &client, &final_url, &zip_path, total_size).await {
            emit(
                "downloading",
                5,
                format!("分片下载异常（{}），自动切换单流校验下载...", e),
            );
            download_single(app, &client, &final_url, &zip_path).await?;
        }
    } else {
        download_single(app, &client, &final_url, &zip_path).await?;
    }

    emit("extracting", 80, "校验通过，正在解压新版本...".into());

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

/// Install a locally downloaded basalt-*-windows-x64.zip directly (for IDM / browser downloads).
pub async fn install_from_local_zip(
    app: &AppHandle,
    old_engine_dir: &str,
    zip_file: &str,
    github_proxy: &str,
) -> Result<String, String> {
    let zip_path = PathBuf::from(zip_file);
    verify_zip_header(&zip_path, None)?;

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

    let stem = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("basalt-local")
        .to_string();

    emit("extracting", 30, format!("正在解压本地安装包 {}...", stem));

    let engines_root = app_data_dir().join("engines");
    fs::create_dir_all(&engines_root).map_err(|e| e.to_string())?;
    let target_dir = engines_root.join(&stem);
    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    let zip_clone = zip_path.clone();
    let target_clone = target_dir.clone();
    tokio::task::spawn_blocking(move || extract_zip_flattened(&zip_clone, &target_clone))
        .await
        .map_err(|e| e.to_string())??;

    emit("migrating", 75, "正在自动初始化独立 Python 环境 (uv sync)...".into());
    ensure_python_env_async(&target_dir, github_proxy, false).await?;

    emit("migrating", 92, "正在迁移专家缓存配置...".into());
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

    emit("done", 100, format!("本地安装包导入成功：{}", stem));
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
