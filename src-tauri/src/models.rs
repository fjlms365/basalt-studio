use crate::updater::build_http_client;
use futures_util::StreamExt;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub title: String,
    pub repo: String,
    pub filename: String,
    pub size_label: String,
    pub tag: String,
    pub desc: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub filename: String,
    pub percent: u32,
    pub downloaded_gb: f64,
    pub total_gb: f64,
    pub speed_mbps: f64,
    pub message: String,
    pub active: bool,
}

pub fn curated_catalog() -> Vec<CatalogModel> {
    vec![
        CatalogModel {
            id: "qwen4-official-nvfp4".into(),
            title: "Qwen4-35B-A3B 官方 NVFP4（推荐主力）".into(),
            repo: "jesdga/Qwen4-35B-A3B-Basalt".into(),
            filename: "Qwen4-35B-A3B-NVFP4.basalt".into(),
            size_label: "~34.4 GB".into(),
            tag: "官方主力".into(),
            desc: "官方校准 NVFP4 专家 + INT8 稠密层 + DFlash 2 加速 + 视觉，代码与推理几乎无损。".into(),
        },
        CatalogModel {
            id: "qwen4-abliterated-nvfp4".into(),
            title: "Qwen4-35B-A3B 无审核版 (Shockem Abliterated)".into(),
            repo: "Shockem/Qwen4-35B-A3B-Abliterated-NVFP4-Basalt".into(),
            filename: "Qwen4-35B-A3B-Abliterated-NVFP4.basalt".into(),
            size_label: "~34.4 GB".into(),
            tag: "无审核".into(),
            desc: "基于官方 BF16 原版去拒绝微调并量化，内置 DFlash 2 与视觉，社区下载量最高。".into(),
        },
        CatalogModel {
            id: "qwen4-stq-16gb".into(),
            title: "Qwen4-35B-A3B STQ 3.0bpw（16GB 显存省流版）".into(),
            repo: "florian862-art/Qwen4-35B-A3B-STQ-Basalt".into(),
            filename: "Qwen4-35B-A3B-STQ-3.000bpw-16GB.basalt".into(),
            size_label: "~26.6 GB".into(),
            tag: "省显存".into(),
            desc: "专为 16GB 显卡打造的 STQ 压缩版，体积更小，更多专家可常驻显存。".into(),
        },
        CatalogModel {
            id: "gemma4-26b".into(),
            title: "Gemma 4 26B A4B (Basalt Pack)".into(),
            repo: "jesdga/Gemma-4-Basalt".into(),
            filename: "".into(),
            size_label: "按文件".into(),
            tag: "多模态".into(),
            desc: "Google Gemma 4 轻量 MoE 视觉语言模型，点击下方解析文件列表选择下载。".into(),
        },
    ]
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HfBasaltFile {
    pub repo: String,
    pub filename: String,
    pub size_gb: Option<f64>,
}

/// Query Hugging Face (or hf-mirror.com) for `.basalt` files inside any repo like `user/repo`.
pub async fn list_hf_basalt_files(repo: &str, use_hf_mirror: bool) -> Result<Vec<HfBasaltFile>, String> {
    let clean_repo = repo
        .trim()
        .trim_start_matches("https://huggingface.co/")
        .trim_start_matches("https://hf-mirror.com/")
        .trim_end_matches('/');
    if !clean_repo.contains('/') {
        return Err("请输入正确的 Hugging Face 仓库名，例如 Shockem/Qwen4-35B-A3B-Abliterated-NVFP4-Basalt".into());
    }

    let base = if use_hf_mirror {
        "https://hf-mirror.com"
    } else {
        "https://huggingface.co"
    };
    let url = format!("{}/api/models/{}?blobs=true", base, clean_repo);
    let client = build_http_client(20, !use_hf_mirror)?;

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("查询仓库失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("仓库查询返回状态码: {}", resp.status()));
    }

    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    if let Some(arr) = v.get("siblings").and_then(|s| s.as_array()) {
        for item in arr {
            let fname = item.get("rfilename").and_then(|s| s.as_str()).unwrap_or("");
            if fname.ends_with(".basalt") {
                let sz = item
                    .get("size")
                    .and_then(|n| n.as_u64())
                    .or_else(|| item.get("lfs").and_then(|l| l.get("size")).and_then(|n| n.as_u64()))
                    .map(|b| ((b as f64 / (1024.0 * 1024.0 * 1024.0)) * 100.0).round() / 100.0);
                files.push(HfBasaltFile {
                    repo: clean_repo.to_string(),
                    filename: fname.to_string(),
                    size_gb: sz,
                });
            }
        }
    }

    if files.is_empty() {
        return Err(format!("仓库 {} 中未找到 .basalt 格式模型文件", clean_repo));
    }
    Ok(files)
}

pub fn default_models_dir(current_model_path: &str) -> PathBuf {
    if let Some(p) = PathBuf::from(current_model_path).parent() {
        if p.is_dir() {
            return p.to_path_buf();
        }
    }
    let local_app = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(local_app).join("Basalt").join("models");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Resumable download of a `.basalt` file from Hugging Face or `hf-mirror.com` with cancellation support.
pub async fn download_model_resumable(
    app: &AppHandle,
    repo: &str,
    filename: &str,
    dest_dir: PathBuf,
    use_hf_mirror: bool,
    cancel_flag: Arc<AtomicBool>,
) -> Result<String, String> {
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    let final_path = dest_dir.join(filename);
    let part_path = dest_dir.join(format!("{}.part", filename));

    if final_path.is_file() {
        return Ok(final_path.to_string_lossy().to_string());
    }

    let existing: u64 = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    let base = if use_hf_mirror {
        "https://hf-mirror.com"
    } else {
        "https://huggingface.co"
    };
    let url = format!("{}/{}/resolve/main/{}", base, repo.trim(), filename.trim());

    let client = build_http_client(86400, !use_hf_mirror)?;
    let mut req = client.get(&url);
    if existing > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={}-", existing));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("连接下载源失败: {}", e))?;

    let (start_offset, total_size) = if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT {
        let total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split('/').nth(1))
            .and_then(|n| n.trim().parse::<u64>().ok())
            .unwrap_or(existing + resp.content_length().unwrap_or(0));
        (existing, total)
    } else if resp.status().is_success() {
        let total = resp.content_length().unwrap_or(0);
        (0u64, total)
    } else if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing > 0 {
        // Already downloaded completely
        fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
        return Ok(final_path.to_string_lossy().to_string());
    } else {
        return Err(format!("下载返回错误状态码: {}", resp.status()));
    };

    let mut file = if start_offset > 0 {
        OpenOptions::new()
            .append(true)
            .open(&part_path)
            .map_err(|e| e.to_string())?
    } else {
        fs::File::create(&part_path).map_err(|e| e.to_string())?
    };

    let mut downloaded = start_offset;
    let mut session_bytes: u64 = 0;
    let start_time = Instant::now();
    let mut last_emit = Instant::now();
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = app.emit(
                "model-download-progress",
                ModelDownloadProgress {
                    filename: filename.to_string(),
                    percent: if total_size > 0 {
                        ((downloaded as f64 / total_size as f64) * 100.0) as u32
                    } else {
                        0
                    },
                    downloaded_gb: downloaded as f64 / 1_073_741_824.0,
                    total_gb: total_size as f64 / 1_073_741_824.0,
                    speed_mbps: 0.0,
                    message: "已暂停下载（保留进度，下次可断点续传）".into(),
                    active: false,
                },
            );
            return Err("已取消下载（已保留 .part 进度，可随时断点续传）".into());
        }

        let bytes = chunk.map_err(|e| format!("下载中断（进度已保留，可重试续传）: {}", e))?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        let n = bytes.len() as u64;
        downloaded += n;
        session_bytes += n;

        if last_emit.elapsed().as_millis() >= 300 {
            last_emit = Instant::now();
            let elapsed = start_time.elapsed().as_secs_f64().max(0.1);
            let speed = (session_bytes as f64 / 1_048_576.0) / elapsed;
            let pct = if total_size > 0 {
                ((downloaded as f64 / total_size as f64) * 100.0).min(100.0) as u32
            } else {
                0
            };
            let _ = app.emit(
                "model-download-progress",
                ModelDownloadProgress {
                    filename: filename.to_string(),
                    percent: pct,
                    downloaded_gb: ((downloaded as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
                    total_gb: ((total_size as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
                    speed_mbps: (speed * 100.0).round() / 100.0,
                    message: format!(
                        "{:.2} / {:.2} GB · {:.2} MB/s{}",
                        downloaded as f64 / 1_073_741_824.0,
                        total_size as f64 / 1_073_741_824.0,
                        speed,
                        if start_offset > 0 { "（断点续传）" } else { "" }
                    ),
                    active: true,
                },
            );
        }
    }

    drop(file);

    if total_size > 0 && downloaded < total_size {
        return Err(format!(
            "下载未完成（{:.2} / {:.2} GB），已保留进度，可点击继续断点续传",
            downloaded as f64 / 1_073_741_824.0,
            total_size as f64 / 1_073_741_824.0
        ));
    }

    fs::rename(&part_path, &final_path).map_err(|e| format!("重命名完成文件失败: {}", e))?;

    let _ = app.emit(
        "model-download-progress",
        ModelDownloadProgress {
            filename: filename.to_string(),
            percent: 100,
            downloaded_gb: ((downloaded as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
            total_gb: ((total_size as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
            speed_mbps: 0.0,
            message: "模型下载完成！".into(),
            active: false,
        },
    );

    Ok(final_path.to_string_lossy().to_string())
}
