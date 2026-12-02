//! Owns the app-server bundled with Codex Desktop.
//!
//! The desktop app is a client of this server: `launchctl setenv` points the app at it, and
//! the app reads that when it starts. The server is ready before the variable is set. It runs
//! in its own process group and outlives a host restart (launchd's `kickstart -k`, an update),
//! so the app keeps its connection and the next host adopts the same server; `mau uninstall`
//! stops it. The app is never opened by the host: a closed app connects when it is opened. A
//! running app that is not connected is relaunched once, and only when none of its threads is
//! working. No cloud remote-control method is used here: the only listener is on loopback.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
};

const APP: &str = "/Applications/ChatGPT.app";
/// The app's main process: `pgrep -f` pattern, anchored so helpers and the CLI don't match.
const APP_MAIN: &str = "^/Applications/ChatGPT.app/Contents/MacOS/ChatGPT( |$)";
const CLI: &str =
    "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";
const NODE_REPL: &str = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl";
const DEFAULT_PORT: u16 = 14555;
const ENV_URL: &str = "CODEX_APP_SERVER_WS_URL";
/// The rollouts of Codex Desktop's own threads say so in their first line.
const DESKTOP_ORIGINATOR: &str = "\"originator\":\"Codex Desktop\"";
/// A Desktop thread whose rollout changed this recently is taken to be working.
const BUSY_WINDOW: Duration = Duration::from_secs(120);
/// Rollouts older than this are not looked into for a turn left open.
const OPEN_TURN_WINDOW: Duration = Duration::from_secs(12 * 3600);
/// Never two relaunches of the app closer than this, across host restarts too (the time is
/// the mtime of `relaunched` in the private directory).
const RELAUNCH_GAP: Duration = Duration::from_secs(600);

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
    /// Held while this host owns the server; only a full stop lets it go early.
    #[cfg_attr(not(test), allow(dead_code))]
    lock: std::sync::Mutex<Option<FileLock>>,
    current: std::sync::Mutex<Option<Current>>,
    child: Mutex<Option<Child>>,
    lifecycle: Mutex<()>,
    stopping: AtomicBool,
}

impl Process {
    /// Takes ownership of the bundled server and brings it up in the background, so the host
    /// serves the phone at once. No Codex Desktop on this Mac: `None`, nothing runs.
    pub(super) fn start() -> Result<Option<Arc<Self>>> {
        if !cfg!(target_os = "macos") || std::env::var_os("MAU_NO_CODEX_APP").is_some() {
            return Ok(None);
        }
        if !Path::new(CLI).is_file() || !Path::new(NODE_REPL).is_file() {
            return Ok(None);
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
            stopping: AtomicBool::new(false),
        });
        tokio::spawn(supervise(Arc::downgrade(&process)));
        Ok(Some(process))
    }

    /// The server's URL once it is up; `None` while it starts.
    pub(super) fn url(&self) -> Option<String> {
        lock(&self.current)
            .as_ref()
            .map(|c| format!("ws://127.0.0.1:{}", c.port))
    }

    fn read_state(&self) -> Option<SavedState> {
        read_state(&self.dir)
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

    /// Starts a new server generation in place of `previous`, or on the first start adopts
    /// the exact server recorded in our private state file. Health alone never adopts a port.
    /// The new server takes the old port when it is free, so a connected app reconnects to it
    /// by itself.
    async fn bring_up(
        &self,
        version: String,
        saved: Option<SavedState>,
        previous: Option<Current>,
    ) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().await;
        if self.stopping.load(Ordering::SeqCst) {
            bail!("app-server is shutting down");
        }
        self.kill_child().await;
        if let Some(previous) = previous.as_ref().filter(|p| p.adopted) {
            terminate_pid(previous.pid);
        }
        let preferred = std::env::var("MAU_CODEX_APP_PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .or_else(|| previous.as_ref().map(|p| p.port))
            .or_else(|| saved.as_ref().map(|s| s.port))
            .unwrap_or(DEFAULT_PORT);
        let generation = previous
            .as_ref()
            .map(|p| p.generation)
            .into_iter()
            .chain(saved.as_ref().map(|s| s.generation))
            .max()
            .unwrap_or(0);

        if let Some(saved) = saved.as_ref()
            && owned_server(saved.server_pid, saved.port).await
        {
            // A busy server can miss one probe; the app is connected to it, so ask again.
            if saved.bundle_version == version
                && wait_healthy(saved.port, Duration::from_secs(3)).await
            {
                set_launch_url(saved.port).await?;
                self.install_current(Current {
                    port: saved.port,
                    version,
                    generation: generation.max(1),
                    pid: saved.server_pid,
                    adopted: true,
                })?;
                return Ok(());
            }
            // Ours, but from an older bundle (or sick): it must not stay as an orphan.
            terminate_pid(saved.server_pid);
            wait_port_free(saved.port, Duration::from_secs(5)).await;
        }
        if let Some(previous) = previous.as_ref() {
            wait_port_free(previous.port, Duration::from_secs(5)).await;
        }

        let port = (0..8u16)
            .filter_map(|offset| preferred.checked_add(offset))
            .find(|port| port_free(*port))
            .context("no free loopback port for the bundled app-server")?;
        let mut child = spawn_server(port, &self.dir)?;
        let pid = child.id().context("spawned app-server has no pid")?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            if healthy(port).await {
                break;
            }
            // A server that exits at once (a flag this bundle no longer takes) is not retried
            // on other ports: the supervisor backs off and tries again later.
            if child.try_wait()?.is_some() {
                bail!(
                    "the bundled app-server exited at start (log: {})",
                    self.dir.join("server.log").display()
                );
            }
            if tokio::time::Instant::now() >= deadline {
                stop_child(child).await;
                bail!("the bundled app-server did not become ready on port {port}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // This must precede every app launch or relaunch. A server the app cannot be pointed
        // at is not kept: the supervisor sees no server and tries again.
        if let Err(e) = set_launch_url(port).await {
            stop_child(child).await;
            return Err(e);
        }
        *self.child.lock().await = Some(child);
        self.install_current(Current {
            port,
            version,
            generation: generation + 1,
            pid,
            adopted: false,
        })?;
        Ok(())
    }

    fn install_current(&self, current: Current) -> Result<()> {
        self.write_state(&current)?;
        *lock(&self.current) = Some(current);
        Ok(())
    }

    async fn kill_child(&self) {
        if let Some(child) = self.child.lock().await.take() {
            stop_child(child).await;
        }
    }

    async fn server_exited(&self, current: &Current) -> bool {
        let mut child = self.child.lock().await;
        match child.as_mut() {
            Some(child) => child.try_wait().ok().flatten().is_some(),
            None => !process_alive(current.pid),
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
            stopping: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub(super) fn set_test_port(&self, port: u16) {
        if let Some(current) = lock(&self.current).as_mut() {
            current.port = port;
        }
    }

    /// The host stops (or restarts): the server keeps running for the app and the next host.
    pub(super) fn detach(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    /// Stops the server and sends the app back to its own (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) async fn shutdown(&self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let _lifecycle = self.lifecycle.lock().await;
        let current = lock(&self.current).take();
        let connected = match current.as_ref() {
            Some(current) => desktop_connected(current.port).await,
            None => false,
        };
        self.kill_child().await;
        if let Some(current) = current.as_ref().filter(|c| c.adopted) {
            terminate_pid(current.pid);
        }
        unset_launch_url().await;
        let _ = std::fs::remove_file(self.dir.join("state.json"));
        if connected {
            relaunch_app(&self.dir).await;
        }
        lock(&self.lock).take();
    }
}

/// `mau uninstall`: the host is already stopped; stop the server it left for the app, take
/// the app's variable away and send a connected app back to its own server.
pub(crate) async fn uninstall() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = crate::paths::config_dir().join("codex-app");
    let saved = read_state(&dir);
    let mut connected = false;
    if let Some(saved) = saved.as_ref()
        && owned_server(saved.server_pid, saved.port).await
    {
        connected = desktop_connected(saved.port).await;
        terminate_pid(saved.server_pid);
    }
    unset_launch_url().await;
    let _ = std::fs::remove_file(dir.join("state.json"));
    if connected {
        relaunch_app(&dir).await;
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read_state(dir: &Path) -> Option<SavedState> {
    std::fs::read(dir.join("state.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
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

async fn bundle_version() -> Result<String> {
    let output = Command::new("plutil")
        .args([
            "-extract",
            "CFBundleVersion",
            "raw",
            &format!("{APP}/Contents/Info.plist"),
        ])
        .output()
        .await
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

/// The server's own process group keeps it out of launchd's cleanup of the host's group, and
/// its log goes to a private file rather than a pipe that would break when the host exits.
/// The log is never relayed: at other log levels it can carry message text.
fn spawn_server(port: u16, dir: &Path) -> Result<Child> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("server.log"))
        .context("cannot open the app-server log")?;
    set_private(&dir.join("server.log"), 0o600)?;
    Command::new(CLI)
        .args(server_args(port, &crate::paths::codex_home()))
        .env(
            "RUST_LOG",
            std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()),
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .process_group(0)
        .kill_on_drop(false)
        .spawn()
        .with_context(|| format!("cannot start bundled app-server on port {port}"))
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

async fn wait_healthy(port: u16, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if healthy(port).await {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// SIGTERM first, so the server ends its turns' processes and writes what it has; SIGKILL
/// only if it is still there after three seconds.
async fn stop_child(mut child: Child) {
    if let Some(pid) = child.id() {
        terminate_pid(pid);
        if tokio::time::timeout(Duration::from_secs(3), child.wait())
            .await
            .is_ok()
        {
            return;
        }
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

async fn wait_port_free(port: u16, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !port_free(port) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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

async fn unset_launch_url() {
    let _ = Command::new("launchctl")
        .args(["unsetenv", ENV_URL])
        .status()
        .await;
}

/// Brings the server up (adopting the one a previous host left), then restarts it when it
/// exits or the app's bundle changes. Failures back off up to five minutes, and none of this
/// touches the app beyond `ensure_app`'s rules.
async fn supervise(process: Weak<Process>) {
    let mut failures = 0u32;
    let mut version_checked = tokio::time::Instant::now();
    loop {
        let Some(p) = process.upgrade() else { return };
        if p.stopping.load(Ordering::SeqCst) {
            return;
        }
        let current = lock(&p.current).clone();
        let mut new_version = None;
        let needed = match current.as_ref() {
            None => true,
            Some(current) => {
                if version_checked.elapsed() >= Duration::from_secs(5) {
                    version_checked = tokio::time::Instant::now();
                    if let Ok(actual) = bundle_version().await
                        && actual != current.version
                    {
                        new_version = Some(actual);
                    }
                }
                new_version.is_some() || p.server_exited(current).await
            }
        };
        if needed {
            let version = match new_version {
                Some(version) => Ok(version),
                None => bundle_version().await,
            };
            // Whenever no server runs, the saved one may still be there to adopt (a failed
            // first attempt must not leave it as an orphan).
            let saved = if current.is_none() {
                p.read_state()
            } else {
                None
            };
            let result = match version {
                Ok(version) => {
                    if current.is_some() {
                        eprintln!("codex-app: restarting the bundled app-server");
                    }
                    p.bring_up(version, saved, current).await
                }
                Err(e) => Err(e),
            };
            match result {
                Ok(()) => {
                    failures = 0;
                    tokio::spawn(ensure_app(process.clone()));
                }
                Err(e) => {
                    failures += 1;
                    if !p.stopping.load(Ordering::SeqCst) {
                        eprintln!("codex-app: unavailable: {e:#}");
                    }
                }
            }
        }
        drop(p);
        tokio::time::sleep(retry_delay(failures)).await;
    }
}

/// One second between checks; after failures, 2, 4, 8 … seconds up to five minutes.
fn retry_delay(failures: u32) -> Duration {
    if failures == 0 {
        return Duration::from_secs(1);
    }
    jitter(Duration::from_secs(1 << failures.min(9)).min(Duration::from_secs(300)))
}

fn jitter(delay: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let percent = 80 + nanos % 41;
    delay.mul_f64(percent as f64 / 100.0)
}

/// After a server comes up: a closed app is left closed (it connects when opened); a running
/// app usually reconnects to the same port by itself. One that stays on another server is
/// relaunched once its own threads are quiet, and never twice within `RELAUNCH_GAP`.
async fn ensure_app(process: Weak<Process>) {
    let Some((generation, port)) = process.upgrade().and_then(|p| {
        lock(&p.current)
            .as_ref()
            .map(|current| (current.generation, current.port))
    }) else {
        return;
    };
    let stale = || {
        process.upgrade().is_none_or(|p| {
            p.stopping.load(Ordering::SeqCst)
                || lock(&p.current).as_ref().map(|c| c.generation) != Some(generation)
        })
    };
    if app_pids().await.is_empty() {
        return;
    }
    for _ in 0..20 {
        if stale() || desktop_connected(port).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let Some(dir) = process.upgrade().map(|p| p.dir.clone()) else {
        return;
    };
    if relaunched_recently(&dir) {
        eprintln!("codex-app: Codex Desktop is on another server until it is opened again");
        return;
    }
    while desktop_busy().await {
        if stale() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    if stale() || app_pids().await.is_empty() || desktop_connected(port).await {
        return;
    }
    eprintln!("codex-app: relaunching Codex Desktop to connect it");
    relaunch_app(&dir).await;
}

fn relaunched_recently(dir: &Path) -> bool {
    std::fs::metadata(dir.join("relaunched"))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| SystemTime::now().duration_since(time).ok())
        .is_some_and(|age| age < RELAUNCH_GAP)
}

async fn relaunch_app(dir: &Path) {
    let _ = crate::paths::write_private(&dir.join("relaunched"), b"");
    if quit_app().await {
        let _ = Command::new("open").args(["-a", APP]).status().await;
    } else {
        eprintln!("codex-app: Codex Desktop did not quit; it connects when it is opened again");
    }
}

/// Codex Desktop's established connections to `port`, found by the client's executable: the
/// server's log level does not matter.
async fn desktop_connected(port: u16) -> bool {
    let Ok(output) = Command::new("lsof")
        .args([
            "-nP",
            &format!("-iTCP@127.0.0.1:{port}"),
            "-sTCP:ESTABLISHED",
            "-Fpn",
        ])
        .output()
        .await
    else {
        return false;
    };
    for pid in client_pids(&String::from_utf8_lossy(&output.stdout), port) {
        let Ok(ps) = Command::new("ps")
            .args(["-o", "comm=", "-p", &pid.to_string()])
            .output()
            .await
        else {
            continue;
        };
        if String::from_utf8_lossy(&ps.stdout).starts_with(&format!("{APP}/")) {
            return true;
        }
    }
    false
}

/// The pids in `lsof -Fpn` output with a connection whose far end is `port`.
fn client_pids(lsof: &str, port: u16) -> Vec<u32> {
    let suffix = format!("->127.0.0.1:{port}");
    let mut pid = None;
    let mut pids = Vec::new();
    for line in lsof.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse::<u32>().ok();
        } else if let Some(name) = line.strip_prefix('n')
            && name.ends_with(&suffix)
            && let Some(pid) = pid
            && !pids.contains(&pid)
        {
            pids.push(pid);
        }
    }
    pids
}

/// Whether one of Codex Desktop's own threads is working: a turn on the app's private server
/// would die with a relaunch. Working means its rollout changed within `BUSY_WINDOW`, or its
/// last turn started and never ended (waiting for an approval, or a long silent command).
async fn desktop_busy() -> bool {
    let sessions = crate::paths::codex_home().join("sessions");
    tokio::task::spawn_blocking(move || desktop_turn_open(&sessions, SystemTime::now()))
        .await
        .unwrap_or(true)
}

fn desktop_turn_open(dir: &Path, now: SystemTime) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            // A folder's time changes only when entries are added, not when they are
            // written to: every day folder is looked into.
            if desktop_turn_open(&path, now) {
                return true;
            }
            continue;
        }
        let Some(age) = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
        else {
            continue;
        };
        if age > OPEN_TURN_WINDOW
            || path.extension().is_none_or(|e| e != "jsonl")
            || !first_line_has(&path, DESKTOP_ORIGINATOR)
        {
            continue;
        }
        if age <= BUSY_WINDOW || last_turn_open(&path) {
            return true;
        }
    }
    false
}

/// The end of a rollout: a `task_started` after the last `task_complete` or `turn_aborted`.
fn last_turn_open(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(256 * 1024)));
    let mut tail = Vec::new();
    if file.read_to_end(&mut tail).is_err() {
        return false;
    }
    let tail = String::from_utf8_lossy(&tail);
    let started = tail.rfind("{\"type\":\"task_started\"");
    let ended = ["{\"type\":\"task_complete\"", "{\"type\":\"turn_aborted\""]
        .iter()
        .filter_map(|marker| tail.rfind(marker))
        .max();
    match (started, ended) {
        (Some(started), Some(ended)) => started > ended,
        (Some(_), None) => true,
        _ => false,
    }
}

fn first_line_has(path: &Path, needle: &str) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::with_capacity(8192);
    if file.take(8192).read_to_end(&mut head).is_err() {
        return false;
    }
    let head = String::from_utf8_lossy(&head);
    head.lines()
        .next()
        .is_some_and(|line| line.contains(needle))
}

async fn app_pids() -> Vec<u32> {
    // This user's app only: another account's ChatGPT is not ours to quit or wait for.
    let uid = crate::uid().to_string();
    let Ok(output) = Command::new("pgrep")
        .args(["-U", &uid, "-f", APP_MAIN])
        .output()
        .await
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

/// Asks the app to quit; if it refuses (it can answer AppleScript with "cancelled"), a
/// SIGTERM to its main process only, which quits Electron the same way.
async fn quit_app() -> bool {
    async fn gone(seconds: u32) -> bool {
        for _ in 0..seconds * 2 {
            if app_pids().await.is_empty() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    }
    let _ = Command::new("osascript")
        .args(["-e", "quit app \"ChatGPT\""])
        .output()
        .await;
    if gone(15).await {
        return true;
    }
    for pid in app_pids().await {
        terminate_pid(pid);
    }
    gone(10).await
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
    fn retries_back_off_to_five_minutes() {
        assert_eq!(retry_delay(0), Duration::from_secs(1));
        for failures in 1..40 {
            let delay = retry_delay(failures);
            assert!(
                delay >= Duration::from_millis(1600),
                "{failures}: {delay:?}"
            );
            assert!(delay <= Duration::from_secs(360), "{failures}: {delay:?}");
        }
        assert!(retry_delay(30) >= Duration::from_secs(240));
    }

    #[test]
    fn clients_of_the_port_only() {
        let lsof = "p100\nn127.0.0.1:61138->127.0.0.1:14556\np200\nn127.0.0.1:14556->127.0.0.1:61138\n\
                    p300\nn127.0.0.1:50000->127.0.0.1:14557\np400\nn127.0.0.1:50001->127.0.0.1:14556\n\
                    n127.0.0.1:50002->127.0.0.1:14556\n";
        assert_eq!(client_pids(lsof, 14556), vec![100, 400]);
        assert!(client_pids("", 14556).is_empty());
    }

    #[test]
    fn busy_means_a_fresh_or_open_desktop_turn() {
        let dir = std::env::temp_dir().join(format!("mau-busy-{}", std::process::id()));
        let day = dir.join("2026/12/02");
        std::fs::create_dir_all(&day).unwrap();
        // Times are taken after the files are written: an mtime past `now` counts as nothing.
        let now = || SystemTime::now() + Duration::from_secs(1);
        let later = || SystemTime::now() + BUSY_WINDOW + Duration::from_secs(60);
        let meta = |originator: &str| {
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"originator\":\"{originator}\"}}}}\n"
            )
        };
        let event = |kind: &str| {
            format!("{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"{kind}\"}}}}\n")
        };
        let tui = day.join("rollout-a.jsonl");
        std::fs::write(&tui, meta("codex-tui") + &event("task_started")).unwrap();
        assert!(
            !desktop_turn_open(&dir, now()),
            "a CLI thread does not hold the app"
        );

        let desktop = day.join("rollout-b.jsonl");
        std::fs::write(
            &desktop,
            meta("Codex Desktop") + &event("task_started") + &event("task_complete"),
        )
        .unwrap();
        assert!(desktop_turn_open(&dir, now()), "just written");
        assert!(
            !desktop_turn_open(&dir, later()),
            "quiet and its turn ended"
        );
        assert!(!desktop_turn_open(
            &dir,
            now() + OPEN_TURN_WINDOW + Duration::from_secs(60)
        ));

        // Waiting for an approval writes nothing, but its turn never ended.
        std::fs::write(
            &desktop,
            meta("Codex Desktop")
                + &event("task_started")
                + &event("task_complete")
                + &event("task_started"),
        )
        .unwrap();
        assert!(desktop_turn_open(&dir, later()));
        std::fs::write(
            &desktop,
            meta("Codex Desktop") + &event("task_started") + &event("turn_aborted"),
        )
        .unwrap();
        assert!(!desktop_turn_open(&dir, later()), "a stopped turn ended");

        // Only the first line counts: a message quoting the originator is not a Desktop thread.
        std::fs::write(
            &desktop,
            meta("codex-tui") + "\"originator\":\"Codex Desktop\"\n",
        )
        .unwrap();
        assert!(!desktop_turn_open(&dir, now()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_relaunch_is_remembered_across_hosts() {
        let dir = std::env::temp_dir().join(format!("mau-relaunch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!relaunched_recently(&dir));
        crate::paths::write_private(&dir.join("relaunched"), b"").unwrap();
        assert!(relaunched_recently(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
