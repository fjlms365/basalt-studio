import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Activity,
  CheckCircle2,
  Copy,
  Cpu,
  Download,
  Eraser,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Hexagon,
  Play,
  RefreshCw,
  RotateCw,
  Settings,
  ShieldCheck,
  Square,
  Terminal,
  Trash2,
  Wand2,
  Zap,
} from "lucide-react";
import type {
  EnvDiagnostics,
  LauncherSettings,
  MirrorResult,
  ModelInfo,
  SystemStatus,
  UpdateInfo,
  UpdateProgress,
} from "./types";

type Tab = "dashboard" | "config" | "updater" | "logs";

const PRESETS = [
  {
    id: "balanced-512k",
    title: "主力平衡 · 512K（推荐）",
    desc: "NVFP4 压缩缓存 + 512K 超长上下文 + 4 并发 + 动态看图，兼顾速度与长文。",
    patch: { maxContext: 524288, kv: "nvfp4", maxRunning: 4, vision: true, diskCacheMib: 16384 },
  },
  {
    id: "hq-256k",
    title: "高精度稳妥 · 256K",
    desc: "INT8 缓存几乎无损，适合对超长细节极端敏感的场景。",
    patch: { maxContext: 262144, kv: "int8", maxRunning: 4, vision: true, diskCacheMib: 16384 },
  },
  {
    id: "extreme-1m",
    title: "极限超长 · 1M（实验）",
    desc: "打满 100 万上下文窗口，2 并发；满窗时吐字会变慢，平时短对话不受影响。",
    patch: { maxContext: 1048576, kv: "nvfp4", maxRunning: 2, vision: true, diskCacheMib: 16384 },
  },
];

function formatCtx(ctx: number): string {
  if (ctx >= 1048576) return "1M";
  if (ctx >= 1024) return `${Math.round(ctx / 1024)}K`;
  return String(ctx);
}

export default function App() {
  const [tab, setTab] = useState<Tab>("dashboard");
  const [settings, setSettings] = useState<LauncherSettings | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [status, setStatus] = useState<SystemStatus | null>(null);
  const [installedVer, setInstalledVer] = useState<string>("...");
  const [logs, setLogs] = useState<string[]>([]);
  const [busy, setBusy] = useState<boolean>(false);
  const [toast, setToast] = useState<{ msg: string; error?: boolean } | null>(null);

  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateProg, setUpdateProg] = useState<UpdateProgress | null>(null);
  const [pinging, setPinging] = useState(false);
  const [diag, setDiag] = useState<EnvDiagnostics | null>(null);
  const [repairingEnv, setRepairingEnv] = useState(false);
  const [mirrors, setMirrors] = useState<MirrorResult[]>([]);
  const [probingMirrors, setProbingMirrors] = useState(false);

  const logEndRef = useRef<HTMLDivElement>(null);

  const notify = (msg: string, error = false) => {
    setToast({ msg, error });
    setTimeout(() => setToast((t) => (t?.msg === msg ? null : t)), 3600);
  };

  const refreshAll = async () => {
    try {
      const [s, m, v, l, d] = await Promise.all([
        invoke<LauncherSettings>("get_settings"),
        invoke<ModelInfo[]>("scan_local_models"),
        invoke<string>("get_installed_version"),
        invoke<string[]>("get_logs"),
        invoke<EnvDiagnostics>("get_env_diagnostics"),
      ]);
      setSettings(s);
      setModels(m);
      setInstalledVer(v);
      setLogs(l);
      setDiag(d);
    } catch (e) {
      notify(String(e), true);
    }
  };

  useEffect(() => {
    refreshAll();

    const poll = setInterval(async () => {
      try {
        const st = await invoke<SystemStatus>("get_status");
        setStatus(st);
      } catch {
        // ignore transient errors
      }
    }, 1800);

    let unlistenLog: (() => void) | undefined;
    let unlistenUpd: (() => void) | undefined;

    listen<string>("basalt-log", (ev) => {
      setLogs((prev) => {
        const next = prev.length >= 600 ? prev.slice(prev.length - 599) : prev;
        return [...next, ev.payload];
      });
    }).then((fn) => {
      unlistenLog = fn;
    });

    listen<UpdateProgress>("update-progress", (ev) => {
      setUpdateProg(ev.payload);
    }).then((fn) => {
      unlistenUpd = fn;
    });

    return () => {
      clearInterval(poll);
      unlistenLog?.();
      unlistenUpd?.();
    };
  }, []);

  useEffect(() => {
    if (tab === "logs") {
      logEndRef.current?.scrollIntoView({ behavior: "smooth" });
    }
  }, [logs, tab]);

  const isRunning = Boolean(
    status?.managedRunning || status?.externalRunning || status?.health.reachable
  );
  const isLoading = Boolean(status?.health.loading && !status?.health.loaded);
  const isReady = Boolean(status?.health.loaded);

  const handleStart = async () => {
    setBusy(true);
    try {
      await invoke("start_basalt");
      notify("正在启动 Basalt 模型服务...");
    } catch (e) {
      notify(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async () => {
    setBusy(true);
    try {
      await invoke("stop_basalt", { includeExternal: true });
      notify("已停止 Basalt 模型服务");
    } catch (e) {
      notify(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const handleRestart = async () => {
    setBusy(true);
    try {
      if (settings) {
        await invoke("save_launcher_settings", { settings });
      }
      await invoke("restart_basalt");
      notify("正在保存配置并重启 Basalt...");
    } catch (e) {
      notify(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const handleSave = async () => {
    if (!settings) return;
    try {
      await invoke("save_launcher_settings", { settings });
      notify("配置已保存（重启模型后生效）");
    } catch (e) {
      notify(String(e), true);
    }
  };

  const handleSyncDsh = async () => {
    if (!settings) return;
    try {
      await invoke("save_launcher_settings", { settings });
      const msg = await invoke<string>("sync_dsh_config");
      notify(msg);
    } catch (e) {
      notify(String(e), true);
    }
  };

  const handlePing = async () => {
    setPinging(true);
    try {
      const msg = await invoke<string>("ping_model");
      notify(msg);
    } catch (e) {
      notify(String(e), true);
    } finally {
      setPinging(false);
    }
  };

  const handleClearCache = async () => {
    try {
      const msg = await invoke<string>("clear_server_cache");
      notify(msg);
    } catch (e) {
      notify(String(e), true);
    }
  };

  const handleRepairEnv = async () => {
    setRepairingEnv(true);
    try {
      if (settings) {
        await invoke("save_launcher_settings", { settings });
      }
      const msg = await invoke<string>("repair_python_env");
      notify(msg);
      await refreshAll();
    } catch (e) {
      notify(String(e), true);
    } finally {
      setRepairingEnv(false);
    }
  };

  const handleProbeMirrors = async () => {
    setProbingMirrors(true);
    try {
      const res = await invoke<MirrorResult[]>("probe_github_mirrors");
      setMirrors(res);
      const best = res.find((m) => m.latencyMs !== null);
      if (best && settings) {
        const next = { ...settings, githubProxy: best.prefix };
        setSettings(next);
        await invoke("save_launcher_settings", { settings: next });
        notify(`已自动选定最快线路：${best.label} (${best.latencyMs}ms)`);
      } else {
        notify("测速未找到可用线路，请检查网络或手填加速前缀", true);
      }
    } catch (e) {
      notify(String(e), true);
    } finally {
      setProbingMirrors(false);
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      if (settings) {
        await invoke("save_launcher_settings", { settings });
      }
      const info = await invoke<UpdateInfo>("check_basalt_update");
      setUpdateInfo(info);
      setInstalledVer(info.currentVersion);
      if (info.hasUpdate) {
        notify(`发现新版本 ${info.latestVersion}！`);
      } else {
        notify(`当前已是最新版 (${info.currentVersion})`);
      }
    } catch (e) {
      notify(String(e), true);
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleInstallLocalZip = async () => {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Basalt 安装包", extensions: ["zip"] }],
    });
    if (typeof selected !== "string") return;
    setUpdating(true);
    setUpdateProg({ stage: "extracting", percent: 10, message: "正在读取本地安装包..." });
    try {
      const newDir = await invoke<string>("install_local_basalt_zip", {
        zipPath: selected,
        autoRestart: true,
      });
      notify("本地安装包导入并配置完成！");
      await refreshAll();
      setSettings((s) => (s ? { ...s, engineDir: newDir } : s));
    } catch (e) {
      notify(String(e), true);
    } finally {
      setUpdating(false);
    }
  };

  const handleInstallUpdate = async () => {
    if (!updateInfo) return;
    setUpdating(true);
    setUpdateProg({ stage: "downloading", percent: 0, message: "准备下载..." });
    try {
      const newDir = await invoke<string>("install_basalt_update", {
        downloadUrl: updateInfo.downloadUrl,
        tagName: updateInfo.latestVersion,
        autoRestart: true,
      });
      notify(`更新成功！已切换至 ${updateInfo.latestVersion}`);
      await refreshAll();
      setUpdateInfo((u) => (u ? { ...u, currentVersion: u.latestVersion, hasUpdate: false } : null));
      setSettings((s) => (s ? { ...s, engineDir: newDir } : s));
    } catch (e) {
      notify(String(e), true);
    } finally {
      setUpdating(false);
    }
  };

  const pickModelFile = async () => {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Basalt 模型", extensions: ["basalt"] }],
    });
    if (typeof selected === "string" && settings) {
      setSettings({ ...settings, modelPath: selected });
    }
  };

  const pickEngineDir = async () => {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string" && settings) {
      setSettings({ ...settings, engineDir: selected });
    }
  };

  const apiUrl = `http://127.0.0.1:${settings?.port ?? 8080}/v1`;
  const consoleUrl = `http://127.0.0.1:${settings?.port ?? 8080}/`;

  const gpuPct = status?.gpu
    ? Math.min(100, Math.round((status.gpu.vramUsedMib / Math.max(1, status.gpu.vramTotalMib)) * 100))
    : 0;
  const ramPct = status
    ? Math.min(100, Math.round((status.ramUsedGb / Math.max(1, status.ramTotalGb)) * 100))
    : 0;

  return (
    <div className="layout">
      {/* Sidebar */}
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">
            <Hexagon size={20} />
          </div>
          <div>
            <div className="brand-title">Basalt Studio</div>
            <div className="brand-sub">引擎 {installedVer}</div>
          </div>
        </div>

        <nav className="nav">
          <button
            className={`nav-btn ${tab === "dashboard" ? "active" : ""}`}
            onClick={() => setTab("dashboard")}
          >
            <Activity size={16} /> 总览控制
          </button>
          <button
            className={`nav-btn ${tab === "config" ? "active" : ""}`}
            onClick={() => setTab("config")}
          >
            <Settings size={16} /> 模型与参数
          </button>
          <button
            className={`nav-btn ${tab === "updater" ? "active" : ""}`}
            onClick={() => setTab("updater")}
          >
            <Download size={16} /> 自动更新
            {updateInfo?.hasUpdate && <span className="nav-badge">NEW</span>}
          </button>
          <button
            className={`nav-btn ${tab === "logs" ? "active" : ""}`}
            onClick={() => setTab("logs")}
          >
            <Terminal size={16} /> 实时日志
          </button>
        </nav>

        <div className="sidebar-footer">
          <div className="status-row">
            <span className={`dot ${isReady ? "ok" : isLoading ? "loading" : "off"}`} />
            <span>
              {isReady
                ? "模型运行中"
                : isLoading
                ? `加载中 ${status?.health.percent ?? ""}%`
                : "服务已停止"}
            </span>
          </div>
          <div className="sidebar-meta">
            端口 {settings?.port ?? 8080} · 手动启停（开机不自启）
          </div>
        </div>
      </aside>

      {/* Main */}
      <main className="main">
        {tab === "dashboard" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">控制台</div>
                <div className="page-desc">一键启停本地大模型，实时监控显卡与内存状态</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  className="btn sm"
                  disabled={!isReady || pinging}
                  onClick={handlePing}
                >
                  <Zap size={14} /> {pinging ? "测试中..." : "一键测试"}
                </button>
                <button
                  className="btn sm"
                  disabled={!isReady}
                  onClick={handleClearCache}
                  title="清空 Basalt 内存与 SSD 会话缓存（v0.8.0+）"
                >
                  <Eraser size={14} /> 清缓存
                </button>
                <button
                  className="btn sm"
                  onClick={() => {
                    navigator.clipboard.writeText(apiUrl);
                    notify(`已复制 API 地址：${apiUrl}`);
                  }}
                >
                  <Copy size={14} /> 复制 API
                </button>
                <button
                  className="btn sm"
                  disabled={!isReady}
                  onClick={() => openUrl(consoleUrl)}
                >
                  <ExternalLink size={14} /> 中文控制台
                </button>
              </div>
            </div>

            {diag && !diag.engineExists && (
              <div
                className="card"
                style={{
                  borderColor: "rgba(56, 189, 248, 0.45)",
                  background: "rgba(56, 189, 248, 0.08)",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 16,
                }}
              >
                <div>
                  <div style={{ fontSize: 14.5, fontWeight: 650 }}>欢迎使用 Basalt Studio！</div>
                  <div className="page-desc" style={{ marginTop: 4 }}>
                    当前目录未检测到 Basalt 引擎。点击右侧按钮即可一键下载最新版引擎，并自动创建独立 Python 依赖环境（无需本机手动装 Python）。
                  </div>
                </div>
                <button
                  className="btn primary sm"
                  onClick={() => {
                    setTab("updater");
                    handleCheckUpdate();
                  }}
                >
                  <Download size={14} /> 一键下载引擎
                </button>
              </div>
            )}

            {/* Hero Control */}
            <div className="hero-card">
              <div className="hero-left">
                <div className="hero-model">
                  {status?.health.model ||
                    settings.modelPath.split(/[\\/]/).pop()?.replace(".basalt", "") ||
                    "未选择模型"}
                </div>
                <div className="hero-tags">
                  <span className={`pill ${isReady ? "green" : isLoading ? "amber" : ""}`}>
                    {isReady
                      ? "已就绪 · 可对话"
                      : isLoading
                      ? `权重加载中 ${status?.health.percent ?? 0}%`
                      : "未启动"}
                  </span>
                  <span className="pill cyan">
                    上下文 {formatCtx(status?.health.maxContext || settings.maxContext)}
                  </span>
                  <span className="pill">KV: {settings.kv.toUpperCase()}</span>
                  <span className="pill">并发: {settings.maxRunning}</span>
                  {settings.vision && <span className="pill cyan">支持看图</span>}
                </div>
              </div>

              <div className="hero-actions">
                {!isRunning ? (
                  <button className="btn primary" disabled={busy} onClick={handleStart}>
                    <Play size={16} /> 启动模型
                  </button>
                ) : (
                  <>
                    <button className="btn" disabled={busy} onClick={handleRestart}>
                      <RotateCw size={15} /> 重启
                    </button>
                    <button className="btn danger" disabled={busy} onClick={handleStop}>
                      <Square size={15} /> 停止模型
                    </button>
                  </>
                )}
              </div>
            </div>

            {/* Hardware Monitors */}
            <div className="grid-2">
              <div className="card">
                <div className="metric-head">
                  <span style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    <Cpu size={15} /> {status?.gpu?.name ?? "NVIDIA GPU"}
                  </span>
                  <span>{status?.gpu ? `${status.gpu.tempC}°C · 利用率 ${status.gpu.utilPercent}%` : "--"}</span>
                </div>
                <div className="metric-val">
                  {status?.gpu
                    ? `${(status.gpu.vramUsedMib / 1024).toFixed(1)} / ${(status.gpu.vramTotalMib / 1024).toFixed(1)} GB`
                    : "读取中..."}
                </div>
                <div className="bar-track">
                  <div
                    className={`bar-fill ${gpuPct > 92 ? "amber" : ""}`}
                    style={{ width: `${gpuPct}%` }}
                  />
                </div>
                <div className="bar-sub">
                  <span>显存占用 {gpuPct}%</span>
                  <span>
                    剩余{" "}
                    {status?.gpu
                      ? `${((status.gpu.vramTotalMib - status.gpu.vramUsedMib) / 1024).toFixed(1)} GB`
                      : "--"}
                  </span>
                </div>
              </div>

              <div className="card">
                <div className="metric-head">
                  <span style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    <HardDrive size={15} /> 系统内存 (RAM)
                  </span>
                  <span>{status ? `可用 ${status.ramFreeGb.toFixed(1)} GB` : "--"}</span>
                </div>
                <div className="metric-val">
                  {status ? `${status.ramUsedGb.toFixed(1)} / ${status.ramTotalGb.toFixed(1)} GB` : "读取中..."}
                </div>
                <div className="bar-track">
                  <div
                    className={`bar-fill ${ramPct > 88 ? "amber" : ""}`}
                    style={{ width: `${ramPct}%` }}
                  />
                </div>
                <div className="bar-sub">
                  <span>内存占用 {ramPct}%</span>
                  <span>专家常驻上限 {settings.residentBudgetGib} GiB</span>
                </div>
              </div>
            </div>

            {/* Quick Presets + DSH Sync */}
            <div className="card">
              <div className="header-bar" style={{ marginBottom: 14 }}>
                <div style={{ fontSize: 15, fontWeight: 650, display: "flex", alignItems: "center", gap: 8 }}>
                  <Wand2 size={16} color="#38bdf8" /> 一键场景预设（不懂参数直接点这里）
                </div>
                <button className="btn sm" onClick={handleSyncDsh}>
                  <CheckCircle2 size={14} /> 同步配置到 DeepSeek Harness
                </button>
              </div>
              <div className="grid-3">
                {PRESETS.map((p) => {
                  const active =
                    settings.maxContext === p.patch.maxContext && settings.kv === p.patch.kv;
                  return (
                    <button
                      key={p.id}
                      className={`preset-card ${active ? "selected" : ""}`}
                      onClick={async () => {
                        const next = { ...settings, ...p.patch };
                        setSettings(next);
                        await invoke("save_launcher_settings", { settings: next });
                        notify(`已应用预设：${p.title}（点击重启生效）`);
                      }}
                    >
                      <div className="preset-title">{p.title}</div>
                      <div className="preset-desc">{p.desc}</div>
                    </button>
                  );
                })}
              </div>
            </div>
          </>
        )}

        {tab === "config" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">模型与参数</div>
                <div className="page-desc">已内置防呆校验，保存并重启即可应用到 Basalt</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn" onClick={handleSave}>仅保存</button>
                <button className="btn primary" disabled={busy} onClick={handleRestart}>
                  <RotateCw size={15} /> 保存并重启模型
                </button>
              </div>
            </div>

            <div className="card">
              <div className="form-grid">
                <div className="field full">
                  <label>当前模型文件 (.basalt)</label>
                  <div className="input-row">
                    <input
                      type="text"
                      value={settings.modelPath}
                      onChange={(e) => setSettings({ ...settings, modelPath: e.target.value })}
                    />
                    <button className="btn" onClick={pickModelFile}>
                      <FolderOpen size={15} /> 选择
                    </button>
                  </div>
                  {models.length > 0 && (
                    <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginTop: 4 }}>
                      {models.map((m) => (
                        <button
                          key={m.path}
                          className="btn sm"
                          onClick={() => setSettings({ ...settings, modelPath: m.path })}
                        >
                          {m.name} ({m.sizeGb} GB)
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <div className="field full">
                  <label>Basalt 引擎目录</label>
                  <div className="input-row">
                    <input
                      type="text"
                      value={settings.engineDir}
                      onChange={(e) => setSettings({ ...settings, engineDir: e.target.value })}
                    />
                    <button className="btn" onClick={pickEngineDir}>
                      <FolderOpen size={15} /> 浏览
                    </button>
                  </div>
                </div>

                <div className="field">
                  <label>上下文长度 (max-context)</label>
                  <select
                    value={settings.maxContext}
                    onChange={(e) => setSettings({ ...settings, maxContext: Number(e.target.value) })}
                  >
                    <option value={131072}>128K (131,072)</option>
                    <option value={262144}>256K (262,144)</option>
                    <option value={524288}>512K (524,288 · 推荐)</option>
                    <option value={786432}>768K (786,432)</option>
                    <option value={1048576}>1M (1,048,576 · 实验)</option>
                  </select>
                </div>

                <div className="field">
                  <label>KV 缓存精度</label>
                  <select
                    value={settings.kv}
                    onChange={(e) => setSettings({ ...settings, kv: e.target.value })}
                  >
                    <option value="nvfp4">NVFP4（最省显存 · 512K 推荐）</option>
                    <option value="k8v5">K8V5（折中高精度）</option>
                    <option value="k8v4">K8V4（折中省显存）</option>
                    <option value="int8">INT8（高保真 · 适合 256K）</option>
                    <option value="fp16">FP16（无损 · 显存占用大）</option>
                  </select>
                </div>

                <div className="field">
                  <label>最大并发请求数 (max-running)</label>
                  <input
                    type="number"
                    min={1}
                    max={16}
                    value={settings.maxRunning}
                    onChange={(e) => setSettings({ ...settings, maxRunning: Number(e.target.value) })}
                  />
                  <span className="field-hint">个人使用推荐 2 ~ 4，开太高会多占内存</span>
                </div>

                <div className="field">
                  <label>监听端口 (port)</label>
                  <input
                    type="number"
                    min={1024}
                    max={65535}
                    value={settings.port}
                    onChange={(e) => setSettings({ ...settings, port: Number(e.target.value) })}
                  />
                </div>

                <div className="field">
                  <label>SSD 会话缓存上限 (MiB)</label>
                  <input
                    type="number"
                    min={0}
                    max={65536}
                    step={2048}
                    value={settings.diskCacheMib}
                    onChange={(e) => setSettings({ ...settings, diskCacheMib: Number(e.target.value) })}
                  />
                  <span className="field-hint">空闲长对话自动落盘，0 为关闭</span>
                </div>

                <div className="field">
                  <label>内存专家预算 (GiB)</label>
                  <input
                    type="number"
                    min={1}
                    max={64}
                    value={settings.residentBudgetGib}
                    onChange={(e) => setSettings({ ...settings, residentBudgetGib: Number(e.target.value) })}
                  />
                </div>

                <div className="field full">
                  <div className="toggle-row">
                    <div>
                      <div style={{ fontSize: 13.5, fontWeight: 600 }}>开启动态看图 (vision: dynamic)</div>
                      <div className="field-hint">平时不占额外显存，发送截图时自动借用显存解析</div>
                    </div>
                    <input
                      type="checkbox"
                      checked={settings.vision}
                      onChange={(e) => setSettings({ ...settings, vision: e.target.checked })}
                      style={{ width: 18, height: 18, accentColor: "#38bdf8" }}
                    />
                  </div>
                </div>

                <div className="field full">
                  <div className="toggle-row">
                    <div>
                      <div style={{ fontSize: 13.5, fontWeight: 600 }}>点击右上角关闭时最小化到托盘</div>
                      <div className="field-hint">关闭此项后，点右上角 × 会直接退出软件并停止大模型释放显存</div>
                    </div>
                    <input
                      type="checkbox"
                      checked={settings.closeToTray}
                      onChange={(e) => setSettings({ ...settings, closeToTray: e.target.checked })}
                      style={{ width: 18, height: 18, accentColor: "#38bdf8" }}
                    />
                  </div>
                </div>
              </div>
            </div>
          </>
        )}

        {tab === "updater" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">Basalt 自动更新</div>
                <div className="page-desc">从 GitHub (jesdga95/basalt) 检测并一键更新 Windows x64 引擎，自动保留配置</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn" disabled={updating} onClick={handleInstallLocalZip}>
                  <FolderOpen size={15} /> 导入本地 .zip
                </button>
                <button className="btn primary" disabled={checkingUpdate || updating} onClick={handleCheckUpdate}>
                  <RefreshCw size={15} /> {checkingUpdate ? "检测中..." : "检查更新"}
                </button>
              </div>
            </div>

            <div className="card" style={{ display: "flex", flexDirection: "column", gap: 16 }}>
              <div className="grid-2">
                <div>
                  <div className="field-hint">当前已安装版本</div>
                  <div style={{ fontSize: 22, fontWeight: 700, marginTop: 4 }}>{installedVer}</div>
                </div>
                <div>
                  <div className="field-hint">GitHub 最新版本</div>
                  <div style={{ fontSize: 22, fontWeight: 700, marginTop: 4, color: updateInfo?.hasUpdate ? "#fbbf24" : "#4ade80" }}>
                    {updateInfo ? updateInfo.latestVersion : "点击右上角检查"}
                  </div>
                </div>
              </div>

              <div className="field">
                <div className="header-bar" style={{ marginBottom: 4 }}>
                  <label>下载加速线路（4 线程严格校验下载 · 直连自动走系统代理）</label>
                  <button
                    className="btn sm"
                    disabled={probingMirrors || updating}
                    onClick={handleProbeMirrors}
                  >
                    <Zap size={13} /> {probingMirrors ? "测速中..." : "一键测速选最快线路"}
                  </button>
                </div>
                <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginBottom: 6 }}>
                  {(mirrors.length > 0
                    ? mirrors
                    : [
                        { label: "直连 GitHub（自动走系统代理）", prefix: "", latencyMs: null },
                        { label: "gh-proxy.com", prefix: "https://gh-proxy.com", latencyMs: null },
                        { label: "gh-proxy.org", prefix: "https://gh-proxy.org", latencyMs: null },
                      ]
                  ).map((m) => {
                    const selected = settings.githubProxy.trim() === m.prefix;
                    return (
                      <button
                        key={m.label}
                        className={`btn sm ${selected ? "primary" : ""}`}
                        onClick={async () => {
                          const next = { ...settings, githubProxy: m.prefix };
                          setSettings(next);
                          await invoke("save_launcher_settings", { settings: next });
                        }}
                      >
                        {m.label}
                        {m.latencyMs !== null ? ` · ${m.latencyMs}ms` : ""}
                      </button>
                    );
                  })}
                </div>
                <input
                  type="text"
                  placeholder="也可自定义加速前缀，例如 https://gh-proxy.com（留空则直连 GitHub）"
                  value={settings.githubProxy}
                  onChange={(e) => setSettings({ ...settings, githubProxy: e.target.value })}
                />
              </div>

              {updateProg && (
                <div>
                  <div className="bar-sub" style={{ marginBottom: 6, marginTop: 0 }}>
                    <span>{updateProg.message}</span>
                    <span>{updateProg.percent}%</span>
                  </div>
                  <div className="bar-track">
                    <div className="bar-fill" style={{ width: `${updateProg.percent}%` }} />
                  </div>
                </div>
              )}

              {updateInfo && (
                <>
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
                    <span className="pill">
                      安装包：{updateInfo.assetName || "未找到 windows-x64.zip"} ({updateInfo.assetSizeMb} MB)
                    </span>
                    <button
                      className="btn primary"
                      disabled={updating || !updateInfo.downloadUrl}
                      onClick={handleInstallUpdate}
                    >
                      <Download size={15} />{" "}
                      {updating
                        ? "正在更新..."
                        : updateInfo.hasUpdate
                        ? `一键更新至 ${updateInfo.latestVersion}`
                        : `重新安装 ${updateInfo.latestVersion}`}
                    </button>
                  </div>
                  {updateInfo.releaseNotes && (
                    <div className="release-notes">{updateInfo.releaseNotes}</div>
                  )}
                </>
              )}
            </div>

            {diag && (
              <div className="card" style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div className="header-bar">
                  <div style={{ fontSize: 15, fontWeight: 650, display: "flex", alignItems: "center", gap: 8 }}>
                    <ShieldCheck size={16} color="#38bdf8" /> 运行环境自检（零配置兼容任何电脑）
                  </div>
                  <button
                    className="btn sm"
                    disabled={repairingEnv || !diag.engineExists}
                    onClick={handleRepairEnv}
                  >
                    <RefreshCw size={14} /> {repairingEnv ? "正在同步依赖..." : "一键修复 / 重建 Python 依赖"}
                  </button>
                </div>
                <div className="hero-tags">
                  <span className={`pill ${diag.engineExists ? "green" : "amber"}`}>
                    Basalt 引擎：{diag.engineExists ? "已就绪" : "未找到"}
                  </span>
                  <span className={`pill ${diag.modelExists ? "green" : "amber"}`}>
                    模型文件：{diag.modelExists ? "已就绪" : "未找到"}
                  </span>
                  <span className={`pill ${diag.venvReady ? "green" : "amber"}`}>
                    独立 Python 环境 (.venv)：{diag.venvReady ? "已就绪" : "待自动同步"}
                  </span>
                  <span className={`pill ${diag.uvReady ? "green" : "cyan"}`}>
                    uv 管理器：{diag.uvReady ? "已就绪" : "未安装（需要时自动下载独立版）"}
                  </span>
                </div>
                <div className="field-hint">
                  Basalt Studio 会为每个引擎目录自动维护独立的 .venv（若本机未装 uv 或 Python，会自动下载轻量独立版 uv 并隔离拉取 Python ≥3.12），完全不污染系统环境变量。
                </div>
              </div>
            )}
          </>
        )}

        {tab === "logs" && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">实时日志</div>
                <div className="page-desc">由 Basalt Studio 启动的模型进程实时输出（最近 600 行）</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  className="btn sm"
                  onClick={() => {
                    navigator.clipboard.writeText(logs.join("\n"));
                    notify("已复制全部日志");
                  }}
                >
                  <Copy size={14} /> 复制
                </button>
                <button
                  className="btn sm danger"
                  onClick={async () => {
                    await invoke("clear_logs");
                    setLogs([]);
                  }}
                >
                  <Trash2 size={14} /> 清空
                </button>
              </div>
            </div>

            <div className="log-box">
              {logs.length === 0 ? (
                <div style={{ color: "#64748b" }}>
                  暂无日志。点击“总览控制 → 启动模型”后这里会实时滚动输出。
                </div>
              ) : (
                logs.map((line, i) => {
                  const lower = line.toLowerCase();
                  const cls =
                    lower.includes("error") || lower.includes("crash")
                      ? "err"
                      : lower.includes("warn")
                      ? "warn"
                      : lower.includes("ready") || lower.includes("loaded") || lower.includes("done")
                      ? "ok"
                      : "";
                  return (
                    <div key={i} className={`log-line ${cls}`}>
                      {line}
                    </div>
                  );
                })
              )}
              <div ref={logEndRef} />
            </div>
          </>
        )}
      </main>

      {toast && <div className={`toast ${toast.error ? "error" : ""}`}>{toast.msg}</div>}
    </div>
  );
}
