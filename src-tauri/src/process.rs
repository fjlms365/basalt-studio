use crate::config::{ensure_python_env, find_basalt_python, write_basalt_config, LauncherSettings};
use chrono::Local;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
struct WinJob(HANDLE);

#[cfg(windows)]
unsafe impl Send for WinJob {}
#[cfg(windows)]
unsafe impl Sync for WinJob {}

#[cfg(windows)]
impl WinJob {
    fn new() -> Option<Self> {
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }

    fn assign(&self, child: &Child) {
        unsafe {
            let proc_handle = child.as_raw_handle() as HANDLE;
            AssignProcessToJobObject(self.0, proc_handle);
        }
    }

    fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.0, 0);
        }
    }
}

#[cfg(windows)]
impl Drop for WinJob {
    fn drop(&mut self) {
        unsafe {
            TerminateJobObject(self.0, 0);
            CloseHandle(self.0);
        }
    }
}

pub struct ProcessManager {
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<WinJob>,
    pub logs: Arc<Mutex<VecDeque<String>>>,
}

impl ProcessManager {
    pub fn new() -> Self {
        Self {
            child: None,
            #[cfg(windows)]
            job: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(600))),
        }
    }

    pub fn push_log(&self, app: Option<&AppHandle>, line: String) {
        if let Ok(mut guard) = self.logs.lock() {
            if guard.len() >= 600 {
                guard.pop_front();
            }
            guard.push_back(line.clone());
        }
        if let Some(app) = app {
            let _ = app.emit("basalt-log", line);
        }
    }

    pub fn is_running(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(None) => true,
                _ => {
                    self.child = None;
                    #[cfg(windows)]
                    {
                        self.job = None;
                    }
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn start(&mut self, app: &AppHandle, settings: &LauncherSettings) -> Result<(), String> {
        if self.is_running() {
            return Err("Basalt 已在运行中".into());
        }

        let engine_dir = PathBuf::from(&settings.engine_dir);
        let basalt_exe = engine_dir.join("bin").join("basalt.exe");
        if !basalt_exe.is_file() {
            return Err(format!("找不到 bin\\basalt.exe: {}", basalt_exe.display()));
        }
        if !PathBuf::from(&settings.model_path).is_file() {
            return Err(format!("找不到模型文件: {}", settings.model_path));
        }

        let cfg_path = write_basalt_config(settings)?;

        let py_path = match find_basalt_python(&engine_dir) {
            Some(p) => Some(p),
            None => {
                let ts = Local::now().format("%H:%M:%S");
                self.push_log(
                    Some(app),
                    format!(
                        "[studio {}] 检测到引擎目录缺少 Python 依赖环境，正在自动执行 uv sync...",
                        ts
                    ),
                );
                Some(ensure_python_env(&engine_dir)?)
            }
        };

        let mut cmd = Command::new(&basalt_exe);
        cmd.current_dir(&engine_dir)
            .arg("serve")
            .arg("--config")
            .arg(&cfg_path);

        if let Some(py) = py_path {
            cmd.arg("--python").arg(py);
        }

        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let ts = Local::now().format("%H:%M:%S");
        self.push_log(
            Some(app),
            format!("[studio {}] 启动 Basalt: {}", ts, basalt_exe.display()),
        );

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 basalt.exe 失败: {}", e))?;

        #[cfg(windows)]
        {
            if let Some(job) = WinJob::new() {
                job.assign(&child);
                self.job = Some(job);
            }
        }

        if let Some(stdout) = child.stdout.take() {
            let logs = Arc::clone(&self.logs);
            let app_clone = app.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().flatten() {
                    if let Ok(mut g) = logs.lock() {
                        if g.len() >= 600 {
                            g.pop_front();
                        }
                        g.push_back(line.clone());
                    }
                    let _ = app_clone.emit("basalt-log", line);
                }
            });
        }

        if let Some(stderr) = child.stderr.take() {
            let logs = Arc::clone(&self.logs);
            let app_clone = app.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().flatten() {
                    if let Ok(mut g) = logs.lock() {
                        if g.len() >= 600 {
                            g.pop_front();
                        }
                        g.push_back(line.clone());
                    }
                    let _ = app_clone.emit("basalt-log", line);
                }
            });
        }

        self.child = Some(child);
        Ok(())
    }

    pub fn stop(&mut self, app: Option<&AppHandle>, also_stop_external: bool) {
        #[cfg(windows)]
        {
            if let Some(job) = self.job.take() {
                job.terminate();
            }
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }

        if also_stop_external {
            kill_external_basalt();
        }

        let ts = Local::now().format("%H:%M:%S");
        self.push_log(app, format!("[studio {}] Basalt 已停止", ts));
    }

    pub fn get_logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_logs(&self) {
        if let Ok(mut g) = self.logs.lock() {
            g.clear();
        }
    }
}

/// Stops any externally launched basalt.exe / basalt-watchdog.ps1 / serve.server processes.
pub fn kill_external_basalt() {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Get-CimInstance Win32_Process | Where-Object { ($_.Name -eq 'powershell.exe' -and $_.CommandLine -match 'basalt-watchdog\\.ps1') -or ($_.Name -eq 'python.exe' -and $_.CommandLine -match 'serve\\.server') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; Get-Process -Name basalt -ErrorAction SilentlyContinue | Stop-Process -Force",
        ]);
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    }
}
