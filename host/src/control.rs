//! The Mac's own way in, for tools on it: `mau mcp`, through which an agent that sees every
//! session (the dispatcher) reads and steers them. A Unix socket in the config folder that only
//! this user can open; one JSON request a line, one JSON reply a line (`{"ok": …}` or
//! `{"error": "…"}`). It does what the phone does, through the same calls, and nothing it
//! says leaves the Mac.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, anyhow};
use mau_core::proto::{self, ChatItem, Role, Status};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::watch,
};

use crate::{
    server::{self, Server},
    sessions::{self, Session},
};

/// The socket in `config`.
pub fn socket(config: &Path) -> PathBuf {
    config.join("control.sock")
}

/// What a sessions list says of each message at most, and `read` of one.
const LIST_CLIP: usize = 300;
const READ_CLIP: usize = 4000;
/// Messages `read` gives when not told how many, and at most.
const READ_DEFAULT: usize = 20;
const READ_MAX: usize = 200;

/// One request.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Ask {
    /// Every session: where it is, how it stands, what was said last.
    Sessions,
    /// The last `last` messages of a session (tool calls as one line each).
    Read { id: String, last: Option<usize> },
    /// A message, sent as if typed and submitted.
    Send { id: String, text: String },
    /// An answer to the question the session waits on: a choice's key, or a form's answers
    /// (picks 1-based). `question`, as it was shown: refused if the session asks another now.
    Answer {
        id: String,
        choice: Option<String>,
        question: Option<String>,
        #[serde(default)]
        answers: Vec<proto::FormAnswer>,
    },
    /// Stops the agent's turn.
    Stop { id: String },
    /// A new session; its id once it shows.
    New { agent: String, folder: String, space: Option<String>, prompt: Option<String> },
    Rename { id: String, title: String },
    Close { id: String },
    /// Herdr's spaces, for `New`.
    Spaces,
    /// Folders sessions ran in lately, for `New`.
    Folders,
}

/// Listens on `path` until the host stops, each request run by the server listening now.
pub async fn serve(path: PathBuf, server: watch::Receiver<Option<Arc<Server>>>) {
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("control socket {}: {e}", path.display());
            return;
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
            eprintln!("control socket {}: {e}", path.display());
            return;
        }
    }
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let server = server.clone();
                tokio::spawn(async move {
                    if let Err(e) = connection(stream, server).await {
                        eprintln!("control: {e:#}");
                    }
                });
            }
            Err(e) => {
                eprintln!("control socket: {e}");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
}

async fn connection(stream: UnixStream, server: watch::Receiver<Option<Arc<Server>>>) -> Result<()> {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Some(line) = lines.next_line().await? {
        let r = match serde_json::from_str::<Ask>(&line) {
            Ok(ask) => {
                let s = server.borrow().clone();
                match s {
                    Some(s) => run(&s, ask).await,
                    None => Err(anyhow!("The host is still starting")),
                }
            }
            Err(e) => Err(anyhow!("bad request: {e}")),
        };
        let v = match r {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": format!("{e:#}") }),
        };
        w.write_all(format!("{v}\n").as_bytes()).await?;
    }
    Ok(())
}

async fn run(server: &Server, ask: Ask) -> Result<Value> {
    Ok(match ask {
        Ask::Sessions => Value::Array(list(server).await),
        Ask::Read { id, last } => read(server, &id, last.unwrap_or(READ_DEFAULT).clamp(1, READ_MAX)).await?,
        Ask::Send { id, text } => {
            // Claude runs "!…" as a shell command: an agent passing on what it read elsewhere
            // must not get one run.
            anyhow::ensure!(!text.trim_start().starts_with('!'), "A shell command is not sent from here");
            server.push.from_phone(&id);
            server::send_message(server, &id, &text, true).await?;
            json!("sent")
        }
        Ask::Answer { id, choice, question, answers } => {
            server.push.from_phone(&id);
            match choice {
                _ if !answers.is_empty() => server::answer_form(server, &id, &answers).await?,
                Some(key) => server::answer(server, &id, &key, question.as_deref()).await?,
                None => anyhow::bail!("Give a choice or the form's answers"),
            }
            json!("answered")
        }
        Ask::Stop { id } => {
            server.push.from_phone(&id);
            server::press(server, &id, "Escape").await?;
            json!("stopped")
        }
        Ask::New { agent, folder, space, prompt } => {
            let folder = expand_home(&folder);
            let id = server::new_session(server, &agent, &folder, prompt, None, space, None, None).await?;
            server.push.from_phone(&id);
            json!({ "id": id })
        }
        Ask::Rename { id, title } => {
            server::rename(server, &id, &title).await?;
            json!("renamed")
        }
        Ask::Close { id } => {
            server.reg.backends.close(&server::session(server, &id)?).await?;
            json!("closed")
        }
        Ask::Spaces => serde_json::to_value(server::spaces(server).await)?,
        Ask::Folders => serde_json::to_value(server::folders(server).await)?,
    })
}

/// "~/x" as the full path.
fn expand_home(folder: &str) -> String {
    match folder.strip_prefix("~/") {
        Some(rest) => crate::paths::home().join(rest).to_string_lossy().into_owned(),
        None if folder == "~" => crate::paths::home().to_string_lossy().into_owned(),
        None => folder.to_string(),
    }
}

fn status(s: Status) -> &'static str {
    match s {
        Status::Working => "working",
        Status::Idle => "idle",
        Status::Blocked => "waiting for you",
        Status::Unknown => "unknown",
    }
}

/// Minutes since `ms` (None when never).
fn minutes_ago(ms: i64, now: i64) -> Option<i64> {
    (ms > 0).then(|| (now - ms).max(0) / 60_000)
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// The last thing you said and the last thing the agent said.
fn last_said(items: &[ChatItem]) -> (Option<String>, Option<String>) {
    let last = |role: Role| items.iter().rev().find(|i| i.role == role && !i.text.trim().is_empty()).map(|i| clip(&i.text, LIST_CLIP));
    (last(Role::User), last(Role::Assistant))
}

/// One session as the dispatcher sees it.
fn describe(s: &Session, said: (Option<String>, Option<String>), form: Option<proto::QuestionForm>, now: i64) -> Value {
    let i = &s.info;
    let mut v = json!({
        "id": i.id,
        "agent": i.agent,
        "title": i.title,
        "folder": i.cwd,
        "space": i.group,
        "status": status(i.status),
        "minutes_since_last_message": minutes_ago(i.last_message_ms, now),
        "unread": i.last_reply_ms > i.seen_ms,
    });
    if let Some(id) = &i.space {
        v["space_id"] = json!(id);
    }
    if let Some(t) = said.0 {
        v["you_said_last"] = json!(t);
    }
    if let Some(t) = said.1 {
        v["agent_said_last"] = json!(t);
    }
    if i.status == Status::Blocked {
        add_question(&mut v, s, form);
    }
    v
}

/// What a blocked session asks: its question and choices, or its form.
fn add_question(v: &mut Value, s: &Session, form: Option<proto::QuestionForm>) {
    if let Some(q) = &s.question {
        v["question"] = json!(q);
    }
    if !s.choices.is_empty() {
        v["choices"] = json!(s.choices.iter().map(|c| json!({ "key": c.key, "label": c.label })).collect::<Vec<_>>());
    }
    if let Some(form) = form {
        v["form"] = json!(form
            .questions
            .iter()
            .map(|q| json!({ "question": q.question, "multi": q.multi, "options": q.options.iter().map(|o| &o.label).collect::<Vec<_>>() }))
            .collect::<Vec<_>>());
    }
}

/// The question form a session's transcript waits on, if it is blocked.
async fn form(server: &Server, s: &Session) -> Option<proto::QuestionForm> {
    if s.info.status != Status::Blocked {
        return None;
    }
    server::ask(server, s).await
}

async fn list(server: &Server) -> Vec<Value> {
    let list = server.reg.list.borrow().clone();
    let now = sessions::now_ms();
    let mut out = Vec::with_capacity(list.len());
    for s in &list {
        let said = match &s.transcript {
            Some((path, kind)) => server.reg.transcripts.read(path, *kind, false, |t| last_said(t.items())).await,
            None => (None, None),
        };
        out.push(describe(s, said, form(server, s).await, now));
    }
    out
}

/// A session's last `n` messages, tool calls as one line each.
async fn read(server: &Server, id: &str, n: usize) -> Result<Value> {
    let s = server::session(server, id)?;
    let items: Vec<Value> = match &s.transcript {
        Some((path, kind)) => {
            server
                .reg
                .transcripts
                .read(path, *kind, false, move |t| conversation(t.items(), n))
                .await
        }
        None => vec![],
    };
    let mut v = describe(&s, (None, None), form(server, &s).await, sessions::now_ms());
    v["messages"] = json!(items);
    Ok(v)
}

/// The last `n` messages, each run of tool calls between them as one ("3 steps, the last: …").
fn conversation(items: &[ChatItem], n: usize) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut steps: Vec<&ChatItem> = vec![];
    let flush = |steps: &mut Vec<&ChatItem>, out: &mut Vec<Value>| {
        if let Some(last) = steps.last() {
            let text = match steps.len() {
                1 => clip(&last.text, LIST_CLIP),
                k => format!("{k} steps, the last: {}", clip(&last.text, LIST_CLIP)),
            };
            out.push(json!({ "from": "tool", "text": text }));
        }
        steps.clear();
    };
    for i in items.iter().filter(|i| i.role != Role::Note && !i.text.trim().is_empty()) {
        if i.role == Role::Tool {
            steps.push(i);
        } else {
            flush(&mut steps, &mut out);
            out.push(message(i));
        }
    }
    flush(&mut steps, &mut out);
    out.split_off(out.len().saturating_sub(n))
}

fn message(i: &ChatItem) -> Value {
    let who = match i.role {
        Role::User => "you",
        Role::Assistant => "agent",
        Role::Tool => "tool",
        Role::Recap => "recap",
        Role::Note => "note",
    };
    let max = if i.role == Role::Tool { LIST_CLIP } else { READ_CLIP };
    json!({ "from": who, "text": clip(&i.text, max) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_as_json_lines() {
        let a: Ask = serde_json::from_str(r#"{"op":"send","id":"herdr:w1:p2","text":"go on"}"#).unwrap();
        assert_eq!(a, Ask::Send { id: "herdr:w1:p2".into(), text: "go on".into() });
        let a: Ask = serde_json::from_str(r#"{"op":"read","id":"x"}"#).unwrap();
        assert_eq!(a, Ask::Read { id: "x".into(), last: None });
        let a: Ask = serde_json::from_str(r#"{"op":"answer","id":"x","choice":"1"}"#).unwrap();
        assert_eq!(a, Ask::Answer { id: "x".into(), choice: Some("1".into()), question: None, answers: vec![] });
        let a: Ask = serde_json::from_str(r#"{"op":"new","agent":"claude","folder":"~/p"}"#).unwrap();
        assert_eq!(a, Ask::New { agent: "claude".into(), folder: "~/p".into(), space: None, prompt: None });
        assert!(serde_json::from_str::<Ask>(r#"{"op":"leave"}"#).is_err());
    }

    #[test]
    fn clips_by_characters() {
        assert_eq!(clip("  привет  ", 10), "привет");
        assert_eq!(clip("привет", 3), "при…");
    }

    fn item(role: Role, text: &str) -> ChatItem {
        ChatItem { idx: 0, role, text: text.into(), detail: None, at_ms: 0, tool: None, clipped: false }
    }

    #[test]
    fn last_said_skips_tools_and_empty_messages() {
        let items = [item(Role::User, "fix it"), item(Role::Assistant, "done"), item(Role::Tool, "Bash ls"), item(Role::Assistant, " ")];
        assert_eq!(last_said(&items), (Some("fix it".into()), Some("done".into())));
    }

    #[test]
    fn tool_calls_between_messages_fold_into_one() {
        let items = [item(Role::User, "go"), item(Role::Tool, "Read a"), item(Role::Note, "out"), item(Role::Tool, "Bash b"), item(Role::Assistant, "done"), item(Role::Tool, "Edit c")];
        let texts: Vec<String> = conversation(&items, 10).iter().map(|m| format!("{}: {}", m["from"].as_str().unwrap(), m["text"].as_str().unwrap())).collect();
        assert_eq!(texts, ["you: go", "tool: 2 steps, the last: Bash b", "agent: done", "tool: Edit c"]);
        assert_eq!(conversation(&items, 2).len(), 2);
    }

    #[test]
    fn home_is_expanded() {
        let home = crate::paths::home();
        assert_eq!(expand_home("~/p"), home.join("p").to_string_lossy());
        assert_eq!(expand_home("/tmp"), "/tmp");
    }

    #[tokio::test]
    async fn the_socket_answers_and_only_its_owner_may_open_it() {
        let dir = std::env::temp_dir().join(format!("mau-ctl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = socket(&dir);
        let (_tx, rx) = watch::channel(None);
        tokio::spawn(serve(path.clone(), rx));
        let mut stream = None;
        for _ in 0..50 {
            if let Ok(s) = UnixStream::connect(&path).await {
                stream = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let (r, mut w) = stream.unwrap().into_split();
        let mut lines = BufReader::new(r).lines();
        w.write_all(b"{\"op\":\"sessions\"}\nnot json\n").await.unwrap();
        let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(first["error"], "The host is still starting");
        let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert!(second["error"].as_str().unwrap().starts_with("bad request"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
