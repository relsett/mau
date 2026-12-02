//! Codex Desktop threads through the app-server bundled with ChatGPT.app.
//!
//! Reading the catalog and rollouts never takes the desktop writer lease. The shared socket
//! resumes a thread only to replay a pending request or to retry one failed operation.

mod attach;
mod proc;
mod ws;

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
    pub async fn start() -> anyhow::Result<Option<Arc<Self>>> {
        let Some(process) = proc::Process::start().await? else {
            return Ok(None);
        };
        let app = Self::start_with_process(Some(process));
        if let Err(e) = app.ws.wait_ready(std::time::Duration::from_secs(10)).await {
            app.shutdown().await;
            return Err(e);
        }
        Ok(Some(app))
    }

    fn start_with_process(process: Option<Arc<proc::Process>>) -> Arc<Self> {
        let url = process
            .as_ref()
            .map_or_else(|| "ws://127.0.0.1:14555".to_string(), |p| p.url());
        Self::start_socket(process, url)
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
        self.ws.shutdown();
        if let Some(process) = &self.process {
            process.shutdown_background();
        }
    }
}
