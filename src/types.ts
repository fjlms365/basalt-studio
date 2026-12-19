export interface LauncherSettings {
  engineDir: string;
  modelPath: string;
  port: number;
  maxContext: number;
  kv: string;
  maxRunning: number;
  vision: boolean;
  diskCacheMib: number;
  diskCacheMinFreeMib: number;
  ramReserveMib: number;
  residentBudgetGib: number;
  openBrowserOnStart: boolean;
  githubProxy: string;
  closeToTray: boolean;
}

export interface ModelInfo {
  name: string;
  path: string;
  sizeGb: number;
}

export interface GpuMetrics {
  name: string;
  vramUsedMib: number;
  vramTotalMib: number;
  tempC: number;
  utilPercent: number;
}

export interface BasaltHealth {
  reachable: boolean;
  loaded: boolean;
  loading: boolean;
  percent: number | null;
  model: string | null;
  maxContext: number;
  images: boolean;
}

export interface SystemStatus {
  managedRunning: boolean;
  externalRunning: boolean;
  health: BasaltHealth;
  gpu: GpuMetrics | null;
  ramUsedGb: number;
  ramTotalGb: number;
  ramFreeGb: number;
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseNotes: string;
  publishedAt: string;
  downloadUrl: string;
  assetName: string;
  assetSizeMb: number;
}

export interface UpdateProgress {
  stage: string;
  percent: number;
  message: string;
}

export interface EnvDiagnostics {
  engineExists: boolean;
  modelExists: boolean;
  venvReady: boolean;
  venvPython: string | null;
  uvReady: boolean;
  uvPath: string | null;
}

export interface MirrorResult {
  label: string;
  prefix: string;
  latencyMs: number | null;
}
