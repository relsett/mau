//! Owns the app-server bundled with Codex Desktop.
//!
//! The desktop app is a client of this server.  The server is therefore always ready
//! before `launchctl` is changed or ChatGPT is opened.  No cloud remote-control method is
//! used here: the only listener is on loopback.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::{Mutex, watch},
};

const APP: &str = "/Applications/ChatGPT.app";
const CLI: &str =
    "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";
const NODE_REPL: &str = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl";
const DEFAULT_PORT: u16 = 14555;
const ENV_URL: &str = "CODEX_APP_SERVER_WS_URL";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedState {
    port: u16,
    bundle_version: String,
    server_pid: u32,
    #[serde(default)]
    generation: u64,
}

struct FileLock(std::fs::File);

impl FileLock {
    fn take(path: &Path) -> Result<Option<Self>> {
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        loop {
            // SAFETY: flock only uses the descriptor; `file` keeps it alive for the guard.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Some(Self(file)));
            }
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if error.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(error.into());
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: this is the descriptor owned by the guard. Closing it would also unlock.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

#[derive(Clone)]
struct Current {
    port: u16,
    version: String,
    generation: u64,
    pid: u32,
    adopted: bool,
}

pub(super) struct Process {
    dir: PathBuf,
    lock: std::sync::Mutex<Option<FileLock>>,
    current: std::sync::Mutex<Option<Current>>,
    child: Mutex<Option<Child>>,
    lifecycle: Mutex<()>,
    app_connection: watch::Sender<(u64, bool)>,
    stopping: AtomicBool,
}

impl Process {
    /// Starts (or adopts the previous still-owned) bundled server. A missing app or an
    /// already-owned state directory hides this backend, as the other optional holders do.
    pub(super) async fn start() -> Result<Option<Arc<Self>>> {
        if !cfg!(target_os = "macos") || std::env::var_os("MAU_NO_CODEX_APP").is_some() {
            return Ok(None);
        }
        Self::start_inner().await.map(Some)
    }

    async fn start_inner() -> Result<Arc<Self>> {
        let version = bundle_version()?;
        if !Path::new(CLI).is_file() || !Path::new(NODE_REPL).is_file() {
            bail!("the bundled Codex CLI is not installed");
        }
        let dir = crate::paths::config_dir().join("codex-app");
        private_dir(&dir)?;
        let lock_path = dir.join("server.lock");
        let Some(lock) = FileLock::take(&lock_path)? else {
            bail!("another Mau host owns the app-server");
        };
        set_private(&lock_path, 0o600)?;

        let process = Arc::new(Self {
            dir,
            lock: std::sync::Mutex::new(Some(lock)),
            current: std::sync::Mutex::new(None),
            child: Mutex::new(None),
            lifecycle: Mutex::new(()),
            app_connection: watch::channel((0, false)).0,
            stopping: AtomicBool::new(false),
        });
        let saved = process.read_state();
        process.bring_up(version, saved, true).await?;
        tokio::spawn(supervise(Arc::downgrade(&process)));
        tokio::spawn(ensure_app(Arc::downgrade(&process)));
        Ok(process)
    }

    pub(super) fn url(&self) -> String {
        let port = lock(&self.current)
            .as_ref()
            .map_or(DEFAULT_PORT, |c| c.port);
        format!("ws://127.0.0.1:{port}")
    }

    fn read_state(&self) -> Option<SavedState> {
        std::fs::read(self.dir.join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    fn write_state(&self, current: &Current) -> Result<()> {
        let state = SavedState {
            port: current.port,
            bundle_version: current.version.clone(),
            server_pid: current.pid,
            generation: current.generation,
        };
        crate::paths::write_private(&self.dir.join("state.json"), &serde_json::to_vec(&state)?)
    }

    /// Starts a new server generation, or on initial start adopts only the exact server
    /// recorded in our private state file. Health alone is never enough to adopt a port.
    async fn bring_up(
        self: &Arc<Self>,
        version: String,
        saved: Option<SavedState>,
        allow_adopt: bool,
    ) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().await;
        if self.stopping.load(Ordering::SeqCst) {
            bail!("app-server is shutting down");
        }
        let preferred = std::env::var("MAU_CODEX_APP_PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .or_else(|| saved.as_ref().map(|s| s.port))
            .unwrap_or(DEFAULT_PORT);
        let old_generation = saved.as_ref().map_or(0, |s| s.generation);

        for offset in 0..32u16 {
            let port = preferred
                .checked_add(offset)
                .context("no loopback port available")?;
            if healthy(port).await {
                if let Some(saved) = saved
                    .as_ref()
                    .filter(|s| allow_adopt && offset == 0 && s.port == port)
                {
                    let owned = owned_server(saved.server_pid, port).await;
                    if owned && saved.bundle_version == version {
                        let current = Current {
                            port,
                            version: version.clone(),
                            generation: old_generation.max(1),
                            pid: saved.server_pid,
                            adopted: true,
                        };
                        self.install_current(current).await?;
                        set_launch_url(port).await?;
                        return Ok(());
                    }
                    if owned && saved.bundle_version != version {
                        // The saved server is ours, but its old bundle must not remain an
                        // orphan when the upgraded server moves to another loopback port.
                        terminate_pid(saved.server_pid);
                    }
                }
                continue;
            }

            match spawn_server(port).await {
                Ok(mut child) => {
                    let pid = child.id().context("spawned app-server has no pid")?;
                    if let Some(stderr) = child.stderr.take() {
                        tokio::spawn(read_server_stderr(Arc::downgrade(self), stderr));
                    }
                    *self.child.lock().await = Some(child);
                    if !wait_ready(port, Duration::from_secs(12)).await {
                        self.kill_child().await;
                        continue;
                    }
                    let current = Current {
                        port,
                        version: version.clone(),
                        generation: old_generation + 1,
                        pid,
                        adopted: false,
                    };
                    self.install_current(current).await?;
                    // This must precede every app launch or relaunch.
                    set_launch_url(port).await?;
                    return Ok(());
                }
                Err(_) => continue,
            }
        }
        bail!("no healthy loopback port for the bundled app-server")
    }

    async fn install_current(&self, current: Current) -> Result<()> {
        self.write_state(&current)?;
        self.app_connection
            .send_replace((current.generation, false));
        *lock(&self.current) = Some(current);
        Ok(())
    }

    async fn restart(self: &Arc<Self>, version: String) -> Result<()> {
        let old = lock(&self.current).clone();
        self.kill_child().await;
        if let Some(current) = old.as_ref().filter(|current| current.adopted) {
            terminate_pid(current.pid);
        }
        let generation = old.as_ref().map_or(0, |c| c.generation);
        let port = old.as_ref().map(|c| c.port);
        self.bring_up(
            version,
            Some(SavedState {
                port: port.unwrap_or(DEFAULT_PORT),
                bundle_version: String::new(),
                server_pid: 0,
                generation,
            }),
            false,
        )
        .await?;
        tokio::spawn(ensure_app(Arc::downgrade(self)));
        Ok(())
    }

    async fn kill_child(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
    }

    #[cfg(test)]
    pub(super) fn start_test(port: u16) -> Arc<Self> {
        Arc::new(Self {
            dir: PathBuf::new(),
            lock: std::sync::Mutex::new(None),
            current: std::sync::Mutex::new(Some(Current {
                port,
                version: "test".into(),
                generation: 1,
                pid: 0,
                adopted: false,
            })),
            child: Mutex::new(None),
            lifecycle: Mutex::new(()),
            app_connection: watch::channel((1, false)).0,
            stopping: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub(super) fn set_test_port(&self, port: u16) {
        if let Some(current) = lock(&self.current).as_mut() {
            current.port = port;
        }
    }

    fn mark_desktop_connected(&self) {
        let generation = lock(&self.current).as_ref().map_or(0, |c| c.generation);
        if generation != 0 {
            self.app_connection.send_replace((generation, true));
        }
    }

    fn desktop_connected(&self) -> bool {
        let generation = lock(&self.current).as_ref().map_or(0, |c| c.generation);
        *self.app_connection.borrow() == (generation, true)
    }

    pub(super) fn shutdown_background(&self) {
        if !self.stopping.swap(true, Ordering::SeqCst) {
            if let Ok(mut child) = self.child.try_lock() {
                if let Some(child) = child.as_mut() {
                    let _ = child.start_kill();
                }
            }
        }
    }

    pub(super) async fn shutdown(&self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let _lifecycle = self.lifecycle.lock().await;
        self.kill_child().await;
        if let Some(current) = lock(&self.current).take()
            && current.adopted
        {
            terminate_pid(current.pid);
        }
        let _ = Command::new("launchctl")
            .args(["unsetenv", ENV_URL])
            .status()
            .await;
        let _ = std::fs::remove_file(self.dir.join("state.json"));
        if cfg!(target_os = "macos") && app_running().await {
            quit_app().await;
            let _ = Command::new("open").args(["-a", APP]).status().await;
        }
        lock(&self.lock).take();
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    crate::paths::private_dir(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn set_private(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn bundle_version() -> Result<String> {
    let output = std::process::Command::new("plutil")
        .args([
            "-extract",
            "CFBundleVersion",
            "raw",
            &format!("{APP}/Contents/Info.plist"),
        ])
        .output()
        .context("cannot read the Codex Desktop bundle version")?;
    anyhow::ensure!(
        output.status.success(),
        "cannot read the Codex Desktop bundle version"
    );
    let version = String::from_utf8(output.stdout)?.trim().to_string();
    anyhow::ensure!(!version.is_empty(), "empty Codex Desktop bundle version");
    Ok(version)
}

fn server_args(port: u16, codex_home: &Path) -> Vec<String> {
    vec![
        "-c".into(),
        "features.code_mode_host=true".into(),
        "app-server".into(),
        "--analytics-default-enabled".into(),
        "-c".into(),
        "plugins.codex-app-tools@openai-bundled.mcp_servers.codex_app.enabled=true".into(),
        "--plugin-mcp-launch-cwd".into(),
        "unified-computer-use@openai-bundled".into(),
        "cua_repl".into(),
        codex_home.to_string_lossy().into_owned(),
        "--mcp-launch-cwd".into(),
        "node_repl".into(),
        NODE_REPL.into(),
        codex_home.to_string_lossy().into_owned(),
        "--mcp-launch-cwd".into(),
        "artifact_session".into(),
        NODE_REPL.into(),
        codex_home.to_string_lossy().into_owned(),
        "--listen".into(),
        format!("ws://127.0.0.1:{port}"),
    ]
}

async fn spawn_server(port: u16) -> Result<Child> {
    Command::new(CLI)
        .args(server_args(port, &crate::paths::codex_home()))
        .env(
            "RUST_LOG",
            std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start bundled app-server on port {port}"))
}

async fn read_server_stderr(process: Weak<Process>, stderr: impl tokio::io::AsyncRead + Unpin) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let desktop = line.contains("client_name=\"Codex Desktop\"")
            || line.contains("client_name=Codex Desktop")
            || (line.contains("Codex Desktop") && line.contains("initialize"));
        if desktop {
            if let Some(process) = process.upgrade() {
                process.mark_desktop_connected();
            }
            eprintln!("codex-app: Codex Desktop connected");
        }
        // Do not relay arbitrary server lines: at non-default log levels they can contain
        // authorization data, message text or complete JSON-RPC params.
    }
}

async fn healthy(port: u16) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .build()
    else {
        return false;
    };
    for endpoint in ["healthz", "readyz"] {
        let url = format!("http://127.0.0.1:{port}/{endpoint}");
        let Ok(response) = client.get(url).send().await else {
            return false;
        };
        if response.status() != reqwest::StatusCode::OK {
            return false;
        }
    }
    true
}

async fn wait_ready(port: u16, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if healthy(port).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

async fn set_launch_url(port: u16) -> Result<()> {
    let url = format!("ws://127.0.0.1:{port}");
    let status = Command::new("launchctl")
        .args(["setenv", ENV_URL, &url])
        .status()
        .await?;
    anyhow::ensure!(status.success(), "launchctl could not set {ENV_URL}");
    Ok(())
}

async fn supervise(process: Weak<Process>) {
    let mut backoff = Duration::from_millis(500);
    let mut ticks = 0u64;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(process) = process.upgrade() else {
            return;
        };
        if process.stopping.load(Ordering::SeqCst) {
            return;
        }
        ticks += 1;
        let mut restart_version = None;
        if ticks % 5 == 0 {
            let expected = lock(&process.current).as_ref().map(|c| c.version.clone());
            if let Ok(actual) = bundle_version() {
                if expected.as_deref() != Some(actual.as_str()) {
                    restart_version = Some(actual);
                }
            }
        }

        let exited = {
            let mut child = process.child.lock().await;
            match child.as_mut() {
                Some(child) => child.try_wait().ok().flatten().is_some(),
                None => lock(&process.current)
                    .as_ref()
                    .is_some_and(|c| !process_alive(c.pid)),
            }
        };
        if restart_version.is_none() && !exited {
            backoff = Duration::from_millis(500);
            continue;
        }
        eprintln!("codex-app: restarting the bundled app-server");
        let version = restart_version.unwrap_or_else(|| {
            lock(&process.current)
                .as_ref()
                .map(|c| c.version.clone())
                .unwrap_or_default()
        });
        if version.is_empty() {
            return;
        }
        loop {
            match process.restart(version.clone()).await {
                Ok(()) => break,
                Err(_) if !process.stopping.load(Ordering::SeqCst) => {
                    tokio::time::sleep(jitter(backoff)).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                }
                Err(_) => return,
            }
        }
    }
}

fn jitter(delay: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let percent = 80 + nanos % 41;
    delay.mul_f64(percent as f64 / 100.0)
}

async fn ensure_app(process: Weak<Process>) {
    let Some(process) = process.upgrade() else {
        return;
    };
    let (generation, adopted) = lock(&process.current)
        .as_ref()
        .map_or((0, false), |current| (current.generation, current.adopted));
    if generation == 0 {
        return;
    }
    if app_running().await && (adopted || process.desktop_connected()) {
        return;
    }

    // One launch/relaunch per fresh server generation. An app with an old live connection
    // usually reconnects by itself before the first check completes. A running app adopted
    // with its server is never forced to relaunch without connection evidence. If this CLI
    // build does not log client_name, the shared catalog remains available without a restart.
    for attempt in 0..1 {
        if process.stopping.load(Ordering::SeqCst)
            || lock(&process.current).as_ref().map_or(0, |c| c.generation) != generation
        {
            return;
        }
        if app_running().await {
            if adopted {
                return;
            }
            if attempt == 0 && generation > 1 {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while tokio::time::Instant::now() < deadline && !process.desktop_connected() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                if process.desktop_connected() {
                    return;
                }
            }
            quit_app().await;
        }
        let _ = Command::new("open").args(["-a", APP]).status().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline {
            if process.desktop_connected() {
                return;
            }
            if process.stopping.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

async fn app_running() -> bool {
    Command::new("pgrep")
        .args(["-f", "/Applications/ChatGPT.app/Contents/MacOS/"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

async fn quit_app() {
    let graceful = Command::new("osascript")
        .args(["-e", "quit app \"ChatGPT\""])
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);
    if graceful {
        for _ in 0..10 {
            if !app_running().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    if let Ok(output) = Command::new("pgrep")
        .args(["-f", "/Applications/ChatGPT.app/Contents/MacOS/"])
        .output()
        .await
    {
        for pid in String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.trim().parse::<u32>().ok())
        {
            terminate_pid(pid);
        }
    }
    for _ in 0..10 {
        if !app_running().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn owned_server(pid: u32, port: u16) -> bool {
    if !process_alive(pid) {
        return false;
    }
    let Ok(output) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "args="])
        .output()
        .await
    else {
        return false;
    };
    let args = String::from_utf8_lossy(&output.stdout);
    args.starts_with(CLI)
        && args.contains(" app-server ")
        && args.contains(&format!("ws://127.0.0.1:{port}"))
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: signal zero only probes existence and has no process-side effect.
    (unsafe { libc::kill(pid as i32, 0) == 0 })
        || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn terminate_pid(pid: u32) {
    if pid == 0 || pid > i32::MAX as u32 || pid == std::process::id() {
        return;
    }
    // SAFETY: sending SIGTERM to the recorded server/app pid is the requested cleanup.
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_server_argv_is_exact_and_loopback_only() {
        let args = server_args(14555, Path::new("/Users/me/.codex"));
        assert_eq!(
            &args[..7],
            [
                "-c",
                "features.code_mode_host=true",
                "app-server",
                "--analytics-default-enabled",
                "-c",
                "plugins.codex-app-tools@openai-bundled.mcp_servers.codex_app.enabled=true",
                "--plugin-mcp-launch-cwd"
            ]
        );
        assert_eq!(args.last().unwrap(), "ws://127.0.0.1:14555");
        assert!(
            args.windows(2)
                .any(|a| a == ["--mcp-launch-cwd", "node_repl"])
        );
        assert!(
            args.windows(2)
                .any(|a| a == ["--mcp-launch-cwd", "artifact_session"])
        );
        assert!(!args.iter().any(|a| a.contains("remoteControl/enable")));
    }

    #[test]
    fn reconnect_backoff_jitter_stays_bounded() {
        for _ in 0..100 {
            let delay = jitter(Duration::from_secs(10));
            assert!(delay >= Duration::from_secs(8));
            assert!(delay <= Duration::from_millis(12_001));
        }
    }
}
