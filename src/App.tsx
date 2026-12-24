import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Activity,
  Box,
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
  Plug,
  RefreshCw,
  RotateCw,
  Search,
  Settings,
  ShieldCheck,
  Square,
  Terminal,
  Trash2,
  Wand2,
  XCircle,
  Zap,
} from "lucide-react";
import type {
  CatalogModel,
  EnvDiagnostics,
  HfBasaltFile,
  InstalledEngine,
  LauncherSettings,
  MirrorResult,
  ModelDownloadProgress,
  ModelInfo,
  StudioUpdateInfo,
  SystemStatus,
  UpdateInfo,
  UpdateProgress,
} from "./types";

type Tab = "dashboard" | "models" | "config" | "updater" | "logs";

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
  const [engines, setEngines] = useState<InstalledEngine[]>([]);
  const [catalog, setCatalog] = useState<CatalogModel[]>([]);
  const [status, setStatus] = useState<SystemStatus | null>(null);
  const [installedVer, setInstalledVer] = useState<string>("...");
  const [logs, setLogs] = useState<string[]>([]);
  const [busy, setBusy] = useState<boolean>(false);
  const [toast, setToast] = useState<{ msg: string; error?: boolean } | null>(null);

  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [studioUpdate, setStudioUpdate] = useState<StudioUpdateInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateProg, setUpdateProg] = useState<UpdateProgress | null>(null);
  const [pinging, setPinging] = useState(false);
  const [diag, setDiag] = useState<EnvDiagnostics | null>(null);
  const [repairingEnv, setRepairingEnv] = useState(false);
  const [mirrors, setMirrors] = useState<MirrorResult[]>([]);
  const [probingMirrors, setProbingMirrors] = useState(false);

  // Model Hub state
  const [useHfMirror, setUseHfMirror] = useState(true);
  const [customRepo, setCustomRepo] = useState("");
  const [hfFiles, setHfFiles] = useState<HfBasaltFile[]>([]);
  const [searchingHf, setSearchingHf] = useState(false);
  const [dlProg, setDlProg] = useState<ModelDownloadProgress | null>(null);
  const [downloadingModel, setDownloadingModel] = useState(false);

  const logEndRef = useRef<HTMLDivElement>(null);

  const notify = (msg: string, error = false) => {
    setToast({ msg, error });
    setTimeout(() => setToast((t) => (t?.msg === msg ? null : t)), 3800);
  };

  const refreshAll = async () => {
    try {
      const [s, m, v, l, d, eng, cat] = await Promise.all([
        invoke<LauncherSettings>("get_settings"),
        invoke<ModelInfo[]>("scan_local_models"),
        invoke<string>("get_installed_version"),
        invoke<string[]>("get_logs"),
        invoke<EnvDiagnostics>("get_env_diagnostics"),
        invoke<InstalledEngine[]>("get_installed_engines"),
        invoke<CatalogModel[]>("get_curated_models"),
      ]);
      setSettings(s);
      setModels(m);
      setInstalledVer(v);
      setLogs(l);
      setDiag(d);
      setEngines(eng);
      setCatalog(cat);
    } catch (e) {
      notify(String(e), true);
    }
  };

  useEffect(() => {
    refreshAll();
    invoke<StudioUpdateInfo>("check_studio_update")
      .then((info) => setStudioUpdate(info))
      .catch(() => {});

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
    let unlistenModelDl: (() => void) | undefined;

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

    listen<ModelDownloadProgress>("model-download-progress", (ev) => {
      setDlProg(ev.payload);
    }).then((fn) => {
      unlistenModelDl = fn;
    });

    return () => {
      clearInterval(poll);
      unlistenLog?.();
      unlistenUpd?.();
      unlistenModelDl?.();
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

  const handleRestart = async (overrideSettings?: LauncherSettings) => {
    setBusy(true);
    try {
      const toSave = overrideSettings ?? settings;
      if (toSave) {
        await invoke("save_launcher_settings", { settings: toSave });
      }
      await invoke("restart_basalt");
      notify("正在保存配置并重启 Basalt...");
    } catch (e) {
      notify(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const handleQuickSwitchModel = async (newPath: string) => {
    if (!settings || newPath === settings.modelPath) return;
    const next = { ...settings, modelPath: newPath };
    setSettings(next);
    await invoke("save_launcher_settings", { settings: next });
    if (isRunning) {
      await handleRestart(next);
    } else {
      notify("已切换模型（点击启动模型即可运行）");
    }
  };

  const handleSave = async () => {
    if (!settings) return;
    try {
      await invoke("save_launcher_settings", { settings });
      notify("配置已保存（重启模型后生效）");
      await refreshAll();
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
      const [info, stu] = await Promise.all([
        invoke<UpdateInfo>("check_basalt_update"),
        invoke<StudioUpdateInfo>("check_studio_update").catch(() => null),
      ]);
      setUpdateInfo(info);
      setInstalledVer(info.currentVersion);
      if (stu) setStudioUpdate(stu);
      if (info.hasUpdate) {
        notify(`发现 Basalt 新版本 ${info.latestVersion}！`);
      } else {
        notify(`当前 Basalt 已是最新版 (${info.currentVersion})`);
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

  const handleQueryHf = async (repoInput?: string) => {
    const repo = (repoInput ?? customRepo).trim();
    if (!repo) return;
    setSearchingHf(true);
    try {
      const files = await invoke<HfBasaltFile[]>("query_hf_models", {
        repo,
        useHfMirror,
      });
      setHfFiles(files);
      notify(`在 ${repo} 找到 ${files.length} 个 .basalt 模型文件`);
    } catch (e) {
      notify(String(e), true);
    } finally {
      setSearchingHf(false);
    }
  };

  const handleDownloadModel = async (repo: string, filename: string) => {
    if (downloadingModel) return;
    setDownloadingModel(true);
    setDlProg({
      filename,
      percent: 0,
      downloadedGb: 0,
      totalGb: 0,
      speedMbps: 0,
      message: "正在连接下载源（支持断点续传）...",
      active: true,
    });
    try {
      const savedPath = await invoke<string>("start_model_download", {
        repo,
        filename,
        useHfMirror,
      });
      notify(`模型下载完成：${filename}`);
      await refreshAll();
      if (settings) {
        const next = { ...settings, modelPath: savedPath };
        setSettings(next);
        await invoke("save_launcher_settings", { settings: next });
      }
    } catch (e) {
      notify(String(e), true);
    } finally {
      setDownloadingModel(false);
    }
  };

  const handleCancelModelDl = async () => {
    await invoke("cancel_model_download");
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

  const apiBase = `http://127.0.0.1:${settings?.port ?? 8080}`;
  const apiUrl = `${apiBase}/v1`;
  const consoleUrl = `${apiBase}/`;
  const activeModelName =
    status?.health.model ||
    settings?.modelPath.split(/[\\/]/).pop()?.replace(".basalt", "") ||
    "Qwen4-35B-A3B";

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
            <div className="brand-sub">v0.5.1 · 引擎 {installedVer}</div>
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
            className={`nav-btn ${tab === "models" ? "active" : ""}`}
            onClick={() => setTab("models")}
          >
            <Box size={16} /> 模型中心
            {downloadingModel && <span className="nav-badge">{dlProg?.percent ?? 0}%</span>}
          </button>
          <button
            className={`nav-btn ${tab === "config" ? "active" : ""}`}
            onClick={() => setTab("config")}
          >
            <Settings size={16} /> 引擎参数
          </button>
          <button
            className={`nav-btn ${tab === "updater" ? "active" : ""}`}
            onClick={() => setTab("updater")}
          >
            <Download size={16} /> 版本与更新
            {(updateInfo?.hasUpdate || studioUpdate?.hasUpdate) && (
              <span className="nav-badge">NEW</span>
            )}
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
          <div className="sidebar-meta">端口 {settings?.port ?? 8080} · 手动启停（开机不自启）</div>
        </div>
      </aside>

      {/* Main */}
      <main className="main">
        {tab === "dashboard" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">控制台</div>
                <div className="page-desc">一键切换模型、启停推理服务与实时监控显卡/速度</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn sm" disabled={!isReady || pinging} onClick={handlePing}>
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
                <button className="btn sm" disabled={!isReady} onClick={() => openUrl(consoleUrl)}>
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
                    当前目录未检测到 Basalt 引擎。点击右侧按钮即可一键下载最新版引擎并自动配置独立 Python 环境。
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

            {/* Hero Control + Quick Model Switcher */}
            <div className="hero-card">
              <div className="hero-left" style={{ flex: 1 }}>
                <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                  <div className="hero-model">{activeModelName}</div>
                  {models.length > 1 && (
                    <select
                      value={settings.modelPath}
                      disabled={busy}
                      onChange={(e) => handleQuickSwitchModel(e.target.value)}
                      style={{ width: "auto", maxWidth: 320, padding: "5px 10px", fontSize: 12.5 }}
                      title="快捷切换本地模型"
                    >
                      {models.map((m) => (
                        <option key={m.path} value={m.path}>
                          切换：{m.name} ({m.sizeGb} GB)
                        </option>
                      ))}
                    </select>
                  )}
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
                  {status?.live?.decodeTps != null && status.live.decodeTps > 0 && (
                    <span className="pill green">生成 {status.live.decodeTps} tok/s</span>
                  )}
                  {status?.live?.expertHitPct != null && (
                    <span className="pill cyan">专家命中 {status.live.expertHitPct}%</span>
                  )}
                  {status?.live && status.live.activeSlots > 0 && (
                    <span className="pill amber">活跃请求 {status.live.activeSlots}</span>
                  )}
                </div>
              </div>

              <div className="hero-actions">
                {!isRunning ? (
                  <button className="btn primary" disabled={busy} onClick={handleStart}>
                    <Play size={16} /> 启动模型
                  </button>
                ) : (
                  <>
                    <button className="btn" disabled={busy} onClick={() => handleRestart()}>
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
                  <span>
                    {status?.gpu ? `${status.gpu.tempC}°C · 利用率 ${status.gpu.utilPercent}%` : "--"}
                  </span>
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

            {/* Quick Presets */}
            <div className="card">
              <div className="header-bar" style={{ marginBottom: 14 }}>
                <div style={{ fontSize: 15, fontWeight: 650, display: "flex", alignItems: "center", gap: 8 }}>
                  <Wand2 size={16} color="#38bdf8" /> 一键场景预设（不懂参数直接点这里）
                </div>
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

            {/* Universal Client Connect */}
            <div className="card">
              <div className="header-bar" style={{ marginBottom: 12 }}>
                <div style={{ fontSize: 15, fontWeight: 650, display: "flex", alignItems: "center", gap: 8 }}>
                  <Plug size={16} color="#38bdf8" /> 一键接入主流 AI 客户端（OpenAI & Anthropic 双协议）
                </div>
              </div>
              <div className="grid-3">
                <div className="preset-card" style={{ cursor: "default" }}>
                  <div className="preset-title">DeepSeek Harness</div>
                  <div className="preset-desc">自动写入 512K 上下文、端口与看图开关到 DSH 配置。</div>
                  <button className="btn sm primary" style={{ marginTop: 6 }} onClick={handleSyncDsh}>
                    <CheckCircle2 size={14} /> 一键同步到 DSH
                  </button>
                </div>

                <div className="preset-card" style={{ cursor: "default" }}>
                  <div className="preset-title">Claude Code (Anthropic)</div>
                  <div className="preset-desc">复制环境变量命令，直接把 Claude Code 指向本地 Basalt。</div>
                  <button
                    className="btn sm"
                    style={{ marginTop: 6 }}
                    onClick={() => {
                      const cmd = `set ANTHROPIC_BASE_URL=${apiBase}\nset ANTHROPIC_API_KEY=basalt\nclaude --model ${activeModelName}`;
                      navigator.clipboard.writeText(cmd);
                      notify("已复制 Claude Code 接入命令");
                    }}
                  >
                    <Copy size={14} /> 复制接入命令
                  </button>
                </div>

                <div className="preset-card" style={{ cursor: "default" }}>
                  <div className="preset-title">Cursor / OpenCode / Cherry</div>
                  <div className="preset-desc">OpenAI 兼容接口，API Key 任填（如 basalt）。</div>
                  <button
                    className="btn sm"
                    style={{ marginTop: 6 }}
                    onClick={() => {
                      const txt = `Base URL: ${apiUrl}\nAPI Key: basalt\nModel: ${activeModelName}`;
                      navigator.clipboard.writeText(txt);
                      notify("已复制 OpenAI 通用接入信息");
                    }}
                  >
                    <Copy size={14} /> 复制通用配置
                  </button>
                </div>
              </div>
            </div>
          </>
        )}

        {tab === "models" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">模型中心（断点续传下载 & 快捷切换）</div>
                <div className="page-desc">内置精选 .basalt 模型，也支持粘贴任意 Hugging Face 仓库下载</div>
              </div>
              <label style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 13 }}>
                <input
                  type="checkbox"
                  checked={useHfMirror}
                  onChange={(e) => setUseHfMirror(e.target.checked)}
                  style={{ width: 16, height: 16, accentColor: "#38bdf8" }}
                />
                使用国内镜像 (hf-mirror.com)
              </label>
            </div>

            {dlProg && (
              <div className="card" style={{ borderColor: "rgba(56, 189, 248, 0.4)" }}>
                <div className="header-bar" style={{ marginBottom: 8 }}>
                  <div style={{ fontSize: 13.5, fontWeight: 650 }}>
                    正在下载：{dlProg.filename}（{dlProg.percent}%）
                  </div>
                  {downloadingModel && (
                    <button className="btn sm danger" onClick={handleCancelModelDl}>
                      <XCircle size={14} /> 暂停并保留进度
                    </button>
                  )}
                </div>
                <div className="bar-track">
                  <div className="bar-fill" style={{ width: `${dlProg.percent}%` }} />
                </div>
                <div className="bar-sub">
                  <span>{dlProg.message}</span>
                  <span>{useHfMirror ? "镜像源 hf-mirror.com" : "官方源 huggingface.co"}</span>
                </div>
              </div>
            )}

            {/* Local Models */}
            <div className="card">
              <div className="header-bar" style={{ marginBottom: 12 }}>
                <div style={{ fontSize: 15, fontWeight: 650 }}>本地已下载模型 ({models.length})</div>
                <button className="btn sm" onClick={refreshAll}>
                  <RefreshCw size={13} /> 刷新列表
                </button>
              </div>
              {models.length === 0 ? (
                <div className="field-hint">暂未扫描到 .basalt 模型，可从下方精选列表直接下载。</div>
              ) : (
                <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                  {models.map((m) => {
                    const active = m.path.toLowerCase() === settings.modelPath.toLowerCase();
                    return (
                      <div key={m.path} className="toggle-row">
                        <div>
                          <div style={{ fontSize: 13.5, fontWeight: 650 }}>
                            {m.name}{" "}
                            <span className="pill" style={{ marginLeft: 6 }}>
                              {m.sizeGb} GB
                            </span>
                            {active && (
                              <span className="pill green" style={{ marginLeft: 6 }}>
                                当前使用中
                              </span>
                            )}
                          </div>
                          <div className="field-hint" style={{ marginTop: 2 }}>
                            {m.path}
                          </div>
                        </div>
                        <button
                          className={`btn sm ${active ? "" : "primary"}`}
                          disabled={active || busy}
                          onClick={() => handleQuickSwitchModel(m.path)}
                        >
                          {active ? "已选中" : "切换使用"}
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>

            {/* Curated Catalog */}
            <div className="card">
              <div style={{ fontSize: 15, fontWeight: 650, marginBottom: 12 }}>
                精选 .basalt 模型（支持断点续传）
              </div>
              <div className="grid-2">
                {catalog.map((c) => {
                  const alreadyHave =
                    c.filename !== "" &&
                    models.some((m) => m.name.toLowerCase() === c.filename.toLowerCase());
                  return (
                    <div key={c.id} className="preset-card" style={{ cursor: "default" }}>
                      <div className="header-bar">
                        <div className="preset-title">{c.title}</div>
                        <span className="pill cyan">{c.tag}</span>
                      </div>
                      <div className="preset-desc">{c.desc}</div>
                      <div className="bar-sub" style={{ marginTop: 6, alignItems: "center" }}>
                        <span>
                          {c.repo} · {c.sizeLabel}
                        </span>
                        {c.filename ? (
                          <button
                            className={`btn sm ${alreadyHave ? "" : "primary"}`}
                            disabled={downloadingModel || alreadyHave}
                            onClick={() => handleDownloadModel(c.repo, c.filename)}
                          >
                            <Download size={13} /> {alreadyHave ? "已下载" : "下载 / 续传"}
                          </button>
                        ) : (
                          <button
                            className="btn sm"
                            disabled={searchingHf}
                            onClick={() => {
                              setCustomRepo(c.repo);
                              handleQueryHf(c.repo);
                            }}
                          >
                            <Search size={13} /> 查看文件
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>

            {/* Custom Hugging Face Repo */}
            <div className="card">
              <div style={{ fontSize: 15, fontWeight: 650, marginBottom: 10 }}>
                自定义 Hugging Face 仓库下载
              </div>
              <div className="input-row">
                <input
                  type="text"
                  placeholder="粘贴仓库名，例如 Shockem/Qwen4-35B-A3B-Abliterated-NVFP4-Basalt"
                  value={customRepo}
                  onChange={(e) => setCustomRepo(e.target.value)}
                />
                <button
                  className="btn primary"
                  disabled={searchingHf || !customRepo.trim()}
                  onClick={() => handleQueryHf()}
                >
                  <Search size={15} /> {searchingHf ? "解析中..." : "解析文件"}
                </button>
              </div>
              {hfFiles.length > 0 && (
                <div style={{ display: "flex", flexDirection: "column", gap: 8, marginTop: 12 }}>
                  {hfFiles.map((f) => (
                    <div key={`${f.repo}/${f.filename}`} className="toggle-row">
                      <div>
                        <div style={{ fontSize: 13, fontWeight: 600 }}>{f.filename}</div>
                        <div className="field-hint">
                          {f.repo} {f.sizeGb != null ? `· ${f.sizeGb} GB` : ""}
                        </div>
                      </div>
                      <button
                        className="btn sm primary"
                        disabled={downloadingModel}
                        onClick={() => handleDownloadModel(f.repo, f.filename)}
                      >
                        <Download size={13} /> 下载 / 续传
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </>
        )}

        {tab === "config" && settings && (
          <>
            <div className="header-bar">
              <div>
                <div className="page-title">引擎参数</div>
                <div className="page-desc">已内置防呆校验，保存并重启即可应用到 Basalt</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn" onClick={handleSave}>
                  仅保存
                </button>
                <button className="btn primary" disabled={busy} onClick={() => handleRestart()}>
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
                    onChange={(e) =>
                      setSettings({ ...settings, residentBudgetGib: Number(e.target.value) })
                    }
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
                <div className="page-title">版本与更新</div>
                <div className="page-desc">更新 Basalt 引擎、管理历史版本、检测 Studio 自身更新与环境体检</div>
              </div>
              <div style={{ display: "flex", gap: 8 }}>
                <button className="btn" disabled={updating} onClick={handleInstallLocalZip}>
                  <FolderOpen size={15} /> 导入本地 .zip
                </button>
                <button
                  className="btn primary"
                  disabled={checkingUpdate || updating}
                  onClick={handleCheckUpdate}
                >
                  <RefreshCw size={15} /> {checkingUpdate ? "检测中..." : "检查更新"}
                </button>
              </div>
            </div>

            {studioUpdate?.hasUpdate && (
              <div
                className="card"
                style={{
                  borderColor: "rgba(245, 158, 11, 0.45)",
                  background: "rgba(245, 158, 11, 0.08)",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                }}
              >
                <div>
                  <div style={{ fontSize: 14, fontWeight: 650 }}>
                    Basalt Studio 发现新版本 {studioUpdate.latestVersion}（当前 {studioUpdate.currentVersion}）
                  </div>
                  <div className="field-hint">前往 GitHub Releases 下载最新绿色包覆盖即可</div>
                </div>
                <button className="btn sm primary" onClick={() => openUrl(studioUpdate.releaseUrl)}>
                  <ExternalLink size={14} /> 前往下载
                </button>
              </div>
            )}

            <div className="card" style={{ display: "flex", flexDirection: "column", gap: 16 }}>
              <div className="grid-2">
                <div>
                  <div className="field-hint">当前已安装 Basalt 引擎</div>
                  <div style={{ fontSize: 22, fontWeight: 700, marginTop: 4 }}>{installedVer}</div>
                </div>
                <div>
                  <div className="field-hint">GitHub 最新版本</div>
                  <div
                    style={{
                      fontSize: 22,
                      fontWeight: 700,
                      marginTop: 4,
                      color: updateInfo?.hasUpdate ? "#fbbf24" : "#4ade80",
                    }}
                  >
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
                      安装包：{updateInfo.assetName || "未找到 windows-x64.zip"}
                      {updateInfo.assetSizeMb > 0 ? ` (${updateInfo.assetSizeMb} MB)` : ""}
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

            {/* Installed Engines Manager */}
            {engines.length > 0 && (
              <div className="card" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ fontSize: 15, fontWeight: 650 }}>
                  已安装的 Basalt 引擎版本（可一键回退或清理旧版省空间）
                </div>
                {engines.map((eng) => (
                  <div key={eng.path} className="toggle-row">
                    <div>
                      <div style={{ fontSize: 13.5, fontWeight: 600 }}>
                        {eng.version} · {eng.name}{" "}
                        <span className="pill" style={{ marginLeft: 6 }}>
                          {eng.sizeMb} MB
                        </span>
                        {eng.isActive && (
                          <span className="pill green" style={{ marginLeft: 6 }}>
                            当前使用
                          </span>
                        )}
                      </div>
                      <div className="field-hint">{eng.path}</div>
                    </div>
                    <div style={{ display: "flex", gap: 6 }}>
                      {!eng.isActive && (
                        <>
                          <button
                            className="btn sm"
                            onClick={async () => {
                              const next = { ...settings, engineDir: eng.path };
                              setSettings(next);
                              await invoke("save_launcher_settings", { settings: next });
                              await refreshAll();
                              notify(`已切换到 ${eng.version}（重启生效）`);
                            }}
                          >
                            切换使用
                          </button>
                          <button
                            className="btn sm danger"
                            onClick={async () => {
                              try {
                                await invoke("remove_installed_engine", { path: eng.path });
                                notify(`已删除旧版本 ${eng.name}，释放约 ${eng.sizeMb} MB`);
                                await refreshAll();
                              } catch (e) {
                                notify(String(e), true);
                              }
                            }}
                          >
                            <Trash2 size={13} /> 删除
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}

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
