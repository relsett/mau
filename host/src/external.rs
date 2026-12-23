//! External chat daemons registered as JSON manifests in `<config_dir>/external/*.json`.
//!
//! Each manifest points to an append-only JSONL transcript and a local HTTP endpoint for
//! incoming messages, so headless assistants can appear in Mau with full chat history,
//! voice dictation, and push notifications without living inside a terminal pane.

use std::{
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use mau_core::proto::{SessionInfo, Status};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    sessions::{Backend, Session, folder},
    transcript::Kind,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExternalSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub group: Option<String>,
    pub transcript: PathBuf,
    pub send_url: String,
    #[serde(default)]
    pub status_url: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Clone)]
pub struct External {
    dir: PathBuf,
    status_http: reqwest::Client,
    send_http: reqwest::Client,
}

impl External {
    pub fn new(dir: PathBuf) -> Self {
        let status_http = reqwest::Client::builder()
            .timeout(Duration::from_millis(1200))
            .build()
            .unwrap_or_default();
        let send_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        Self { dir, status_http, send_http }
    }

    fn load_specs(&self) -> Vec<ExternalSpec> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return vec![];
        };
        let mut specs = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            match serde_json::from_slice::<ExternalSpec>(&bytes) {
                Ok(spec) if !spec.id.trim().is_empty() && allowed_url(&spec.send_url) => specs.push(spec),
                Ok(_) => {}
                Err(e) => {
                    if std::env::var_os("MAU_DEBUG").is_some() {
                        eprintln!("external: bad manifest {}: {e}", path.display());
                    }
                }
            }
        }
        specs.sort_by(|a, b| a.id.cmp(&b.id));
        specs
    }

    pub async fn scan(&self) -> Vec<Session> {
        let specs = self.load_specs();
        let mut out = Vec::with_capacity(specs.len());
        for spec in specs {
            let working = self.is_working(&spec).await;
            let cwd = spec
                .cwd
                .clone()
                .or_else(|| spec.transcript.parent().map(|p| p.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "/".into());
            let group = spec.group.clone().unwrap_or_else(|| folder(&cwd));
            let activity_ms = std::fs::metadata(&spec.transcript)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            out.push(Session {
                info: SessionInfo {
                    id: format!("external:{}", spec.id),
                    backend: Backend::External.name().into(),
                    agent: "external".into(),
                    title: spec.title,
                    group,
                    cwd,
                    status: if working { Status::Working } else { Status::Idle },
                    activity_ms,
                    has_chat: true,
                    last_message_ms: 0,
                    last_reply_ms: 0,
                    seen_ms: 0,
                    space: None,
                    space_order: 0,
                    instance: None,
                    holder_group: None,
                },
                backend: Backend::External,
                pane: spec.id,
                tab: String::new(),
                agent_title: None,
                transcript: Some((spec.transcript, Kind::External)),
                question: None,
                choices: vec![],
                form: None,
                activity: None,
                in_front: false,
                working_since: 0,
                reads_screen: false,
                root_pid: None,
            });
        }
        out
    }

    async fn is_working(&self, spec: &ExternalSpec) -> bool {
        let Some(url) = spec.status_url.as_deref().filter(|u| allowed_url(u)) else {
            return false;
        };
        let mut req = self.status_http.get(url);
        if let Some(tok) = spec.token.as_deref().filter(|t| !t.is_empty()) {
            req = req.bearer_auth(tok);
        }
        let Ok(resp) = req.send().await else { return false };
        let Ok(v) = resp.json::<Value>().await else { return false };
        v.get("working").and_then(Value::as_bool).unwrap_or(false)
    }

    pub async fn send(&self, id: &str, text: &str) -> Result<()> {
        let spec = self
            .load_specs()
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| anyhow!("external session '{id}' not found"))?;
        let mut req = self
            .send_http
            .post(&spec.send_url)
            .json(&serde_json::json!({ "text": text, "async": true }));
        if let Some(tok) = spec.token.as_deref().filter(|t| !t.is_empty()) {
            req = req.bearer_auth(tok);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("external send to {}", spec.send_url))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            anyhow::bail!("external session returned {status}: {body}");
        }
        Ok(())
    }
}

fn allowed_url(url: &str) -> bool {
    url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost")
        || url.starts_with("http://[::1]")
        || url.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scans_manifest_and_ignores_invalid_urls() {
        let dir = std::env::temp_dir().join(format!("mau-ext-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let chat = dir.join("chat.jsonl");
        std::fs::write(&chat, "").unwrap();

        std::fs::write(
            dir.join("ok.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": "secretary",
                "title": "Secretary",
                "group": "Secretary",
                "transcript": chat,
                "send_url": "http://127.0.0.1:8765/chat"
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.join("bad.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": "evil",
                "title": "Evil",
                "transcript": chat,
                "send_url": "http://example.com/chat"
            }))
            .unwrap(),
        )
        .unwrap();

        let ext = External::new(dir.clone());
        let list = ext.scan().await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].info.id, "external:secretary");
        assert_eq!(list[0].info.title, "Secretary");
        assert_eq!(list[0].backend, Backend::External);
        assert_eq!(list[0].transcript, Some((chat, Kind::External)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
