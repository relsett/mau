//! Codex Desktop threads through the app-server bundled with ChatGPT.app.
//!
//! Reading the catalog and rollouts never takes the desktop writer lease. The shared socket
//! resumes a thread only to replay a pending request or to retry one failed operation.

mod attach;
mod proc;
mod ws;

pub(crate) use ws::UNCONFIRMED_START;

use std::{path::PathBuf, sync::Arc};

use mau_core::proto::{Choice, QuestionForm, SessionInfo};

pub(crate) struct CodexApp {
    process: Option<Arc<proc::Process>>,
    ws: Arc<ws::Ws>,
    shared: Arc<attach::Shared>,
}

#[derive(Clone, Debug)]
pub(crate) struct CodexThread {
    pub id: String,
    pub info: SessionInfo,
    pub transcript: Option<PathBuf>,
    pub question: Option<String>,
    pub choices: Vec<Choice>,
    pub form: Option<QuestionForm>,
    pub activity: Option<String>,
    pub working_since: i64,
}

impl CodexApp {
    /// Codex Desktop's threads on this Mac, or `None` without the app. Returns at once: the
    /// bundled server comes up in the background and the socket connects when it is ready.
    pub fn start() -> anyhow::Result<Option<Arc<Self>>> {
        let Some(process) = proc::Process::start()? else {
            return Ok(None);
        };
        Ok(Some(Self::start_with_process(Some(process))))
    }

    fn start_with_process(process: Option<Arc<proc::Process>>) -> Arc<Self> {
        Self::start_socket(process, "ws://127.0.0.1:14555".to_string())
    }

    fn start_socket(process: Option<Arc<proc::Process>>, url: String) -> Arc<Self> {
        let (ws, events) = match &process {
            Some(process) => ws::Ws::start_with_process(process, url),
            None => ws::Ws::start(url),
        };
        let app = Arc::new(Self {
            process,
            ws,
            shared: attach::Shared::new(),
        });
        tokio::spawn(attach::run(Arc::downgrade(&app), events));
        app
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn wait_ready(&self, timeout: std::time::Duration) -> anyhow::Result<()> {
        self.ws.wait_ready(timeout).await.map(|_| ())
    }

    /// The host stops: the server stays for the app and for the next host, which adopts it.
    pub fn detach(&self) {
        self.ws.shutdown();
        if let Some(process) = &self.process {
            process.detach();
        }
    }

    /// Stops the server too and sends the app back to its own (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn shutdown(&self) {
        self.ws.shutdown();
        if let Some(process) = &self.process {
            process.shutdown().await;
        }
    }

    #[cfg(test)]
    fn start_test(url: String) -> Arc<Self> {
        Self::start_socket(None, url)
    }
}

impl Drop for CodexApp {
    fn drop(&mut self) {
        self.detach();
    }
}

/// `mau uninstall`: stop the server a host left running for Codex Desktop.
pub(crate) async fn uninstall() {
    proc::uninstall().await;
}
