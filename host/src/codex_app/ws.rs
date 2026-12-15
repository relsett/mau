//! The single shared JSON-RPC WebSocket used by every Codex Desktop thread.
//!
//! Protocol method names and envelope handling live here so an experimental app-server
//! protocol update has one repair point. Payloads are deliberately never logged.

use std::{
    collections::HashMap,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::{Notify, mpsc, oneshot, watch},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

use super::proc::Process;

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const UNCONFIRMED_START: &str = "Codex did not confirm the new thread.";

#[derive(Debug)]
pub(super) enum Event {
    Connected { epoch: u64 },
    Message { epoch: u64, message: Value },
    Disconnected { epoch: u64 },
}

#[derive(Debug)]
pub(super) struct RpcError {
    pub(super) code: i64,
    pub(super) message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Codex app-server error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

pub(super) fn is_thread_not_found(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<RpcError>()
        .is_some_and(|e| e.message.to_ascii_lowercase().contains("thread not found"))
}

pub(super) fn is_no_active_turn(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<RpcError>()
        .is_some_and(|e| e.message.to_ascii_lowercase().contains("no active turn"))
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Pending = HashMap<u64, oneshot::Sender<Result<Value>>>;

struct Outgoing {
    epoch: u64,
    frame: Value,
    deadline: tokio::time::Instant,
}

pub(super) struct Ws {
    url: String,
    process: Option<Weak<Process>>,
    outgoing: mpsc::UnboundedSender<Outgoing>,
    events: mpsc::UnboundedSender<Event>,
    pending: std::sync::Mutex<Pending>,
    next_id: AtomicU64,
    epoch: AtomicU64,
    ready: watch::Sender<Option<u64>>,
    stopping: AtomicBool,
    stop: Notify,
}

impl Ws {
    pub(super) fn start(url: String) -> (Arc<Self>, mpsc::UnboundedReceiver<Event>) {
        Self::start_inner(url, None)
    }

    pub(super) fn start_with_process(
        process: &Arc<Process>,
        url: String,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Event>) {
        Self::start_inner(url, Some(Arc::downgrade(process)))
    }

    fn start_inner(
        url: String,
        process: Option<Weak<Process>>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Event>) {
        let (outgoing, outgoing_rx) = mpsc::unbounded_channel();
        let (events, events_rx) = mpsc::unbounded_channel();
        let ws = Arc::new(Self {
            url,
            process,
            outgoing,
            events,
            pending: std::sync::Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            epoch: AtomicU64::new(0),
            ready: watch::channel(None).0,
            stopping: AtomicBool::new(false),
            stop: Notify::new(),
        });
        tokio::spawn(run(ws.clone(), outgoing_rx));
        (ws, events_rx)
    }

    pub(super) fn current_epoch(&self) -> Option<u64> {
        *self.ready.borrow()
    }

    pub(super) async fn wait_ready(&self, timeout: Duration) -> Result<u64> {
        if let Some(epoch) = self.current_epoch() {
            return Ok(epoch);
        }
        let mut ready = self.ready.subscribe();
        tokio::time::timeout(timeout, async {
            loop {
                if let Some(epoch) = *ready.borrow_and_update() {
                    return Ok(epoch);
                }
                if self.stopping.load(Ordering::SeqCst) {
                    bail!("Codex app-server client stopped");
                }
                ready
                    .changed()
                    .await
                    .context("Codex app-server client stopped")?;
            }
        })
        .await
        .context("timed out waiting for Codex app-server initialize")?
    }

    pub(super) async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let epoch = self
            .current_epoch()
            .context("Codex app-server is not connected")?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (done, result) = oneshot::channel();
        lock(&self.pending).insert(id, done);
        let frame = json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params});
        let start = tokio::time::Instant::now();
        let deadline = start + RPC_TIMEOUT;
        if self
            .outgoing
            .send(Outgoing {
                epoch,
                frame,
                deadline,
            })
            .is_err()
        {
            lock(&self.pending).remove(&id);
            bail!("Codex app-server client stopped");
        }
        let outcome = match tokio::time::timeout_at(deadline, result).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => {
                lock(&self.pending).remove(&id);
                Err(anyhow::anyhow!(
                    "Codex app-server disconnected during {method}"
                ))
            }
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(anyhow::anyhow!(
                    "Codex app-server request {method} timed out"
                ))
            }
        };
        if matches!(
            method,
            "thread/read" | "thread/start" | "thread/resume" | "thread/unsubscribe"
        ) && std::env::var_os("MAU_DEBUG").is_some()
        {
            eprintln!(
                "codex-app: {method} {} ms ok={}",
                start.elapsed().as_millis(),
                outcome.is_ok()
            );
        }
        // After enqueue only an explicit server rejection is safe to retry.
        match outcome {
            Err(error) if method == "thread/start" && !error.is::<RpcError>() => {
                bail!(UNCONFIRMED_START)
            }
            other => other,
        }
    }

    /// Answers a server-originated request on the same socket epoch. A replayed request
    /// carries its new epoch, so a late phone answer can never write to a replacement socket.
    pub(super) fn respond(&self, epoch: u64, id: Value, result: Value) -> Result<()> {
        anyhow::ensure!(
            self.current_epoch() == Some(epoch),
            "the Codex request belongs to a disconnected socket"
        );
        self.outgoing.send(Outgoing {
            epoch,
            frame: json!({"jsonrpc":"2.0", "id":id, "result":result}),
            deadline: tokio::time::Instant::now() + RPC_TIMEOUT,
        })?;
        Ok(())
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    pub(super) fn shutdown(&self) {
        if !self.stopping.swap(true, Ordering::SeqCst) {
            self.stop.notify_waiters();
            self.fail_pending();
        }
    }

    fn fail_pending(&self) {
        let pending = std::mem::take(&mut *lock(&self.pending));
        for (_, done) in pending {
            let _ = done.send(Err(anyhow::anyhow!("Codex app-server disconnected")));
        }
    }

    fn complete(&self, id: u64, reply: Result<Value>) {
        if let Some(done) = lock(&self.pending).remove(&id) {
            let _ = done.send(reply);
        }
    }

    async fn write(socket: &mut Socket, value: Value) -> Result<()> {
        // Each connection has one select loop and therefore one writer. Text frames
        // intentionally do not negotiate Codex's zstd-stream-v1 extension.
        socket.send(Message::Text(value.to_string().into())).await?;
        Ok(())
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn run(ws: Arc<Ws>, mut outgoing: mpsc::UnboundedReceiver<Outgoing>) {
    let mut backoff = Duration::from_millis(500);
    while !ws.stopping.load(Ordering::SeqCst) {
        let process = ws.process.as_ref().and_then(Weak::upgrade);
        let process_url = match process.as_ref().map(|process| process.url()) {
            // The server is still starting (or restarting): never another port meanwhile.
            Some(None) => {
                drop(process);
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            }
            Some(url) => url,
            None => None,
        };
        let url = process_url.as_deref().unwrap_or(&ws.url);
        match connect_async(url).await {
            Ok((socket, _)) => {
                let epoch = ws.epoch.fetch_add(1, Ordering::Relaxed) + 1;
                match initialize(ws.clone(), socket, epoch, &mut outgoing).await {
                    Ok(()) => backoff = Duration::from_millis(500),
                    Err(e) => {
                        eprintln!("codex-app: connection failed: {e:#}");
                        tokio::time::sleep(jitter(backoff)).await;
                        backoff = (backoff * 2).min(Duration::from_secs(10));
                    }
                }
            }
            Err(e) => {
                eprintln!("codex-app: connect failed: {e:#}");
                tokio::time::sleep(jitter(backoff)).await;
                backoff = (backoff * 2).min(Duration::from_secs(10));
            }
        }
    }
    ws.fail_pending();
}

async fn initialize(
    ws: Arc<Ws>,
    mut socket: Socket,
    epoch: u64,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
) -> Result<()> {
    let id = ws.next_id.fetch_add(1, Ordering::Relaxed);
    let frame = json!({
        "jsonrpc":"2.0",
        "id":id,
        "method":"initialize",
        "params":{
            "clientInfo":{"name":"mau-app", "title":"Mau", "version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true, "requestAttestation":false, "requiredHumanApproval":true}
        }
    });
    Ws::write(&mut socket, frame).await?;

    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(message) = socket.next().await {
            let text = match message? {
                Message::Text(text) => text,
                Message::Ping(payload) => {
                    socket.send(Message::Pong(payload)).await?;
                    continue;
                }
                Message::Pong(_) => continue,
                Message::Close(_) => bail!("Codex app-server closed during initialize"),
                _ => continue,
            };
            let value: Value = serde_json::from_str(&text)?;
            if value.get("id").and_then(Value::as_u64) == Some(id) && value.get("method").is_none()
            {
                if let Some(error) = value.get("error") {
                    return Err(rpc_error(error).into());
                }
                let result = value
                    .get("result")
                    .cloned()
                    .context("initialize has no result")?;
                let agent = result
                    .get("userAgent")
                    .and_then(Value::as_str)
                    .context("initialize has no userAgent")?;
                anyhow::ensure!(!agent.is_empty(), "initialize has an empty userAgent");
                anyhow::ensure!(
                    result
                        .get("codexHome")
                        .and_then(Value::as_str)
                        .is_some_and(|home| !home.is_empty()),
                    "initialize has no codexHome"
                );
                return Ok(());
            }
            if value.get("method").is_some() {
                let _ = ws.events.send(Event::Message {
                    epoch,
                    message: value,
                });
            }
        }
        bail!("Codex app-server closed during initialize")
    })
    .await
    .context("Codex app-server initialize timed out")??;
    ws.ready.send_replace(Some(epoch));
    let _ = ws.events.send(Event::Connected { epoch });
    let result = connected(ws.clone(), &mut socket, epoch, outgoing).await;
    if ws.ready.borrow().as_ref() == Some(&epoch) {
        ws.ready.send_replace(None);
    }
    ws.fail_pending();
    let _ = ws.events.send(Event::Disconnected { epoch });
    let _ = socket.close(None).await;
    result
}

// Kept separate from initialize to make it explicit that all requests wait for a successful
// initialize and its validated userAgent/codexHome identity.
async fn connected(
    ws: Arc<Ws>,
    socket: &mut Socket,
    epoch: u64,
    outgoing: &mut mpsc::UnboundedReceiver<Outgoing>,
) -> Result<()> {
    loop {
        // `notify_waiters` reaches only a select that is waiting: a shutdown that came while
        // this loop handled a frame is seen here.
        if ws.stopping.load(Ordering::SeqCst) {
            return Ok(());
        }
        tokio::select! {
            _ = ws.stop.notified() => return Ok(()),
            outgoing = outgoing.recv() => {
                let Some(outgoing) = outgoing else { bail!("Codex app-server writer closed") };
                if outgoing.epoch != epoch {
                    // A request queued on the old socket must not run after reconnect. Fail
                    // its waiter now; server responses from the old epoch are simply dropped.
                    if outgoing.frame.get("method").is_some()
                        && let Some(id) = outgoing.frame.get("id").and_then(Value::as_u64)
                    {
                        ws.complete(id, Err(anyhow::anyhow!("Codex app-server disconnected before the request was sent")));
                    }
                    continue;
                }
                // A request can time out in the queue behind a blocked write. Never
                // start a late turn or thread after its caller has already given up.
                if outgoing.frame.get("method").is_some()
                    && let Some(id) = outgoing.frame.get("id").and_then(Value::as_u64)
                {
                    let mut pending = lock(&ws.pending);
                    if outgoing.deadline <= tokio::time::Instant::now()
                        || pending.get(&id).is_none_or(oneshot::Sender::is_closed)
                    {
                        pending.remove(&id);
                        continue;
                    }
                }
                tokio::time::timeout_at(outgoing.deadline, Ws::write(socket, outgoing.frame))
                    .await.context("Codex app-server write timed out")??;
            }
            incoming = socket.next() => {
                let Some(incoming) = incoming else { bail!("Codex app-server disconnected") };
                match incoming? {
                    Message::Text(text) => {
                        let value: Value = serde_json::from_str(&text)?;
                        if value.get("method").is_some() {
                            let _ = ws.events.send(Event::Message { epoch, message: value });
                        } else if let Some(id) = value.get("id").and_then(Value::as_u64) {
                            let reply = if let Some(error) = value.get("error") {
                                Err(rpc_error(error).into())
                            } else {
                                value.get("result").cloned().context("JSON-RPC response has no result")
                            };
                            ws.complete(id, reply);
                        }
                    }
                    Message::Ping(payload) => socket.send(Message::Pong(payload)).await?,
                    Message::Pong(_) => {}
                    Message::Close(_) => bail!("Codex app-server disconnected"),
                    _ => {}
                }
            }
        }
    }
}

fn rpc_error(error: &Value) -> RpcError {
    RpcError {
        code: error.get("code").and_then(Value::as_i64).unwrap_or(-32600),
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("request failed")
            .to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{net::TcpListener, sync::Notify};
    use tokio_tungstenite::accept_async;

    async fn initialize_server(socket: &mut WebSocketStream<TcpStream>) {
        let message = socket.next().await.unwrap().unwrap();
        let Message::Text(text) = message else {
            panic!("expected initialize")
        };
        let request: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(request["method"], "initialize");
        assert_eq!(request["params"]["capabilities"]["experimentalApi"], true);
        assert_eq!(
            request["params"]["capabilities"]["requestAttestation"],
            false
        );
        assert_eq!(
            request["params"]["capabilities"]["requiredHumanApproval"],
            true
        );
        socket
            .send(Message::Text(
                json!({
                    "jsonrpc":"2.0", "id":request["id"],
                    "result":{"userAgent":"codex-cli/0.171.0-alpha.13.2", "codexHome":"/tmp/codex"}
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn handshake_correlates_pending_rpc_and_uses_user_agent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            initialize_server(&mut socket).await;
            let request = socket.next().await.unwrap().unwrap();
            let Message::Text(text) = request else {
                panic!("expected RPC")
            };
            let request: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(request["method"], "thread/list");
            socket.send(Message::Text(json!({"jsonrpc":"2.0", "id":request["id"], "result":{"data":[], "nextCursor":null}}).to_string().into())).await.unwrap();
        });
        let (ws, _events) = Ws::start(format!("ws://{address}"));
        ws.wait_ready(Duration::from_secs(2)).await.unwrap();
        let result = ws
            .request("thread/list", json!({"limit":50}))
            .await
            .unwrap();
        assert_eq!(result["data"], json!([]));
        ws.shutdown();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn missing_initialize_result_fails_attach() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            let message = socket.next().await.unwrap().unwrap();
            let Message::Text(text) = message else {
                panic!("expected initialize")
            };
            let request: Value = serde_json::from_str(&text).unwrap();
            socket.send(Message::Text(json!({"jsonrpc":"2.0", "id":request["id"], "error":{"code":-32600, "message":"no initialize"}}).to_string().into())).await.unwrap();
        });
        let (ws, _events) = Ws::start(format!("ws://{address}"));
        let error = ws.wait_ready(Duration::from_millis(300)).await.unwrap_err();
        assert!(error.to_string().contains("timed out"));
        ws.shutdown();
    }

    #[tokio::test]
    async fn reconnect_reinitializes_and_changes_epoch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = accept_async(stream).await.unwrap();
                initialize_server(&mut socket).await;
                // Dropping the first socket must invalidate its pending requests and epoch.
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        });
        let (ws, mut events) = Ws::start(format!("ws://{address}"));
        let first = ws.wait_ready(Duration::from_secs(2)).await.unwrap();
        while !matches!(events.recv().await, Some(Event::Disconnected { .. })) {}
        let second = ws.wait_ready(Duration::from_secs(3)).await.unwrap();
        assert!(second > first, "first={first} second={second}");
        ws.shutdown();
    }

    #[tokio::test]
    async fn reconnect_uses_replacement_process_url() {
        let first_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let first_address = first_listener.local_addr().unwrap();
        let second_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let second_address = second_listener.local_addr().unwrap();
        let replace = Arc::new(Notify::new());
        let server_replace = replace.clone();
        let first_server = tokio::spawn(async move {
            let (stream, _) = first_listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            initialize_server(&mut socket).await;
            server_replace.notified().await;
        });
        let second_server = tokio::spawn(async move {
            let (stream, _) = second_listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            initialize_server(&mut socket).await;
            tokio::time::sleep(Duration::from_millis(30)).await;
        });
        let process = Process::start_test(first_address.port());
        let (ws, mut events) = Ws::start_with_process(&process, process.url().unwrap());
        let first = ws.wait_ready(Duration::from_secs(2)).await.unwrap();
        process.set_test_port(second_address.port());
        replace.notify_one();
        while !matches!(
            events.recv().await,
            Some(Event::Disconnected { epoch }) if epoch == first
        ) {}
        let second = ws.wait_ready(Duration::from_secs(3)).await.unwrap();
        assert!(second > first, "first={first} second={second}");
        ws.shutdown();
        first_server.await.unwrap();
        second_server.await.unwrap();
    }
}
