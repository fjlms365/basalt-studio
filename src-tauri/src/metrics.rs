use serde::Serialize;
use std::process::Command;
use sysinfo::System;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMetrics {
    pub name: String,
    pub vram_used_mib: u64,
    pub vram_total_mib: u64,
    pub temp_c: u32,
    pub util_percent: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BasaltHealth {
    pub reachable: bool,
    pub loaded: bool,
    pub loading: bool,
    pub percent: Option<u32>,
    pub model: Option<String>,
    pub max_context: u32,
    pub images: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BasaltLiveMetrics {
    pub decode_tps: Option<f64>,
    pub prefill_tps: Option<f64>,
    pub active_slots: u32,
    pub expert_hit_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    pub managed_running: bool,
    pub external_running: bool,
    pub health: BasaltHealth,
    pub live: Option<BasaltLiveMetrics>,
    pub gpu: Option<GpuMetrics>,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub ram_free_gb: f64,
}

pub fn read_gpu_metrics() -> Option<GpuMetrics> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.used,memory.total,temperature.gpu,utilization.gpu",
        "--format=csv,noheader,nounits",
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.len() < 5 {
        return None;
    }

    Some(GpuMetrics {
        name: parts[0].to_string(),
        vram_used_mib: parts[1].parse().unwrap_or(0),
        vram_total_mib: parts[2].parse().unwrap_or(0),
        temp_c: parts[3].parse::<f64>().unwrap_or(0.0).round() as u32,
        util_percent: parts[4].parse::<f64>().unwrap_or(0.0).round() as u32,
    })
}

pub async fn query_health(port: u16) -> BasaltHealth {
    let url = format!("http://127.0.0.1:{}/health", port);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(1200))
        .build();

    if let Ok(client) = client {
        if let Ok(resp) = client.get(&url).send().await {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                return BasaltHealth {
                    reachable: true,
                    loaded: v.get("loaded").and_then(|b| b.as_bool()).unwrap_or(false),
                    loading: v.get("loading").and_then(|b| b.as_bool()).unwrap_or(false),
                    percent: v.get("percent").and_then(|n| n.as_u64()).map(|n| n as u32),
                    model: v.get("model").and_then(|s| s.as_str()).map(|s| s.to_string()),
                    max_context: v.get("max_context").and_then(|n| n.as_u64()).unwrap_or(0) as u32,
                    images: v.get("images").and_then(|b| b.as_bool()).unwrap_or(false),
                };
            }
        }
    }

    BasaltHealth {
        reachable: false,
        loaded: false,
        loading: false,
        percent: None,
        model: None,
        max_context: 0,
        images: false,
    }
}

pub async fn query_live_metrics(port: u16) -> Option<BasaltLiveMetrics> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(900))
        .no_proxy()
        .build()
        .ok()?;
    let url = format!("http://127.0.0.1:{}/metrics", port);
    let resp = client.get(&url).send().await.ok()?;
    let v: serde_json::Value = resp.json().await.ok()?;

    let decode_tps = v
        .pointer("/live/decode_tps")
        .or_else(|| v.pointer("/decode_tps"))
        .or_else(|| v.pointer("/last_request/decode_tps"))
        .and_then(|n| n.as_f64())
        .map(|x| (x * 10.0).round() / 10.0);

    let prefill_tps = v
        .pointer("/live/prefill_tps")
        .or_else(|| v.pointer("/prefill_tps"))
        .or_else(|| v.pointer("/last_request/prefill_tps"))
        .and_then(|n| n.as_f64())
        .map(|x| x.round());

    let active_slots = v
        .pointer("/live/active_slots")
        .or_else(|| v.pointer("/slots/active"))
        .and_then(|n| n.as_u64())
        .unwrap_or(0) as u32;

    let expert_hit_pct = v
        .pointer("/last_request/hit_pct")
        .or_else(|| v.pointer("/experts/hit_pct"))
        .and_then(|n| n.as_f64())
        .map(|x| (x * 10.0).round() / 10.0);

    Some(BasaltLiveMetrics {
        decode_tps,
        prefill_tps,
        active_slots,
        expert_hit_pct,
    })
}

pub async fn collect_status(port: u16, managed_running: bool) -> SystemStatus {
    let health = query_health(port).await;
    let external_running = !managed_running && health.reachable;
    let live = if health.loaded {
        query_live_metrics(port).await
    } else {
        None
    };
    let gpu = tokio::task::spawn_blocking(read_gpu_metrics).await.ok().flatten();

    let mut sys = System::new();
    sys.refresh_memory();
    let total = sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0);
    let avail = sys.available_memory() as f64 / (1024.0 * 1024.0 * 1024.0);
    let used = (total - avail).max(0.0);

    SystemStatus {
        managed_running,
        external_running,
        health,
        live,
        gpu,
        ram_used_gb: (used * 10.0).round() / 10.0,
        ram_total_gb: (total * 10.0).round() / 10.0,
        ram_free_gb: (avail * 10.0).round() / 10.0,
    }
}
