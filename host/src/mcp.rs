//! `mau mcp`: an MCP server on stdin and stdout for an agent that looks after every session on
//! this Mac (the dispatcher). Each tool is one request to the running host's control socket
//! (see `control`), so it sees and does what the phone does.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// The MCP version we speak when the client asks for one we don't know.
const PROTOCOL: &str = "2025-06-18";
const KNOWN_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "Mau's tools see every agent session on this Mac (Claude, Codex and others, in Herdr, tmux and the Codex app) and act in them as the person would from the phone. Call `sessions` first; ids change when a pane closes.";

/// Serves until stdin closes.
pub async fn serve(socket: &Path) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => answer(socket, &msg).await,
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(r) = reply {
            out.write_all(format!("{r}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

/// The reply to one message; none to a notification.
async fn answer(socket: &Path, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL);
            let version = if KNOWN_PROTOCOLS.contains(&asked) { asked } else { PROTOCOL };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "mau", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call(socket, &msg["params"]).await),
        _ => Err(json!({ "code": -32601, "message": format!("no method {method}") })),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    })
}

/// A tool's result: the host's answer as text, or its error.
async fn call(socket: &Path, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or_default();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let space = args.get("space").and_then(Value::as_str).filter(|_| name == "sessions").map(str::to_lowercase);
    let args = if name == "sessions" { json!({}) } else { args };
    let r = match request(name, args) {
        Ok(req) => ask_host(socket, &req).await,
        Err(e) => Err(e),
    };
    let r = r.map(|v| match name {
        "sessions" => sessions_text(&v, space.as_deref()),
        "read" => read_text(&v),
        _ => text(&v),
    });
    match r {
        Ok(t) => json!({ "content": [{ "type": "text", "text": t }] }),
        Err(e) => json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true }),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

/// "5m", "3h", "4d": how long ago, short.
fn ago(minutes: Option<i64>) -> String {
    match minutes {
        None => "never".into(),
        Some(m) if m < 60 => format!("{m}m"),
        Some(m) if m < 48 * 60 => format!("{}h", m / 60),
        Some(m) => format!("{}d", m / 1440),
    }
}

/// How recent a session must be for its last words to be listed (minutes).
const RECENT: i64 = 24 * 60;
/// Characters of the agent's last words in the list.
const LAST_WORDS: usize = 120;

/// One line a session, grouped by space; the last words of the ones that are recent, unread
/// or waiting, and what a waiting one asks. `space`: only spaces whose name has it.
fn sessions_text(v: &Value, space: Option<&str>) -> String {
    let empty = vec![];
    let list = v.as_array().unwrap_or(&empty);
    let mut groups: Vec<(&str, Vec<&Value>)> = vec![];
    for s in list {
        let g = s["space"].as_str().unwrap_or_default();
        if space.is_some_and(|want| !g.to_lowercase().contains(want)) {
            continue;
        }
        match groups.iter_mut().find(|(name, _)| *name == g) {
            Some((_, l)) => l.push(s),
            None => groups.push((g, vec![s])),
        }
    }
    if groups.is_empty() {
        return match space {
            Some(want) => format!("No space matches \"{want}\"."),
            None => "No sessions.".into(),
        };
    }
    let mut out = String::new();
    for (name, list) in groups {
        let id = list.iter().find_map(|s| s["space_id"].as_str()).map(|i| format!(" ({i})")).unwrap_or_default();
        out += &format!("## {}{id}\n", if name.is_empty() { "-" } else { name });
        for s in list {
            let minutes = s["minutes_since_last_message"].as_i64();
            let status = s["status"].as_str().unwrap_or_default();
            let unread = s["unread"].as_bool().unwrap_or(false);
            out += &format!("- {} {} {} {}{} \"{}\"", s["id"].as_str().unwrap_or_default(), s["agent"].as_str().unwrap_or_default(), status, ago(minutes), if unread { " unread" } else { "" }, s["title"].as_str().unwrap_or_default());
            let waiting = status == "waiting for you";
            if (waiting || unread || minutes.is_some_and(|m| m < RECENT))
                && let Some(t) = s["agent_said_last"].as_str()
            {
                let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                let t = match t.char_indices().nth(LAST_WORDS) {
                    Some((at, _)) => format!("{}…", &t[..at]),
                    None => t,
                };
                out += &format!(" — {t}");
            }
            out += "\n";
            if let Some(q) = s["question"].as_str() {
                out += &format!("  asks: {q}\n");
            }
            if let Some(c) = s["choices"].as_array() {
                let c: Vec<String> = c.iter().map(|c| format!("[{}] {}", c["key"].as_str().unwrap_or_default(), c["label"].as_str().unwrap_or_default())).collect();
                out += &format!("  choices: {}\n", c.join("  "));
            }
            if let Some(f) = s["form"].as_array() {
                for q in f {
                    let opts: Vec<String> = q["options"].as_array().map(|o| o.iter().enumerate().map(|(i, o)| format!("{}) {}", i + 1, o.as_str().unwrap_or_default())).collect()).unwrap_or_default();
                    out += &format!("  form: {} — {}\n", q["question"].as_str().unwrap_or_default(), opts.join("  "));
                }
            }
        }
    }
    out
}

/// A session's messages as a conversation.
fn read_text(v: &Value) -> String {
    let mut head = v.clone();
    let messages = head.as_object_mut().and_then(|o| o.remove("messages")).unwrap_or_default();
    let mut out = sessions_text(&json!([head]), None);
    out += "\n";
    for m in messages.as_array().into_iter().flatten() {
        out += &format!("{}: {}\n\n", m["from"].as_str().unwrap_or_default(), m["text"].as_str().unwrap_or_default());
    }
    out
}

/// The control socket's request for tool `name`.
fn request(name: &str, args: Value) -> Result<Value> {
    anyhow::ensure!(tools().iter().any(|t| t["name"] == name), "no tool {name}");
    let mut req = match args {
        Value::Object(m) => m,
        Value::Null => Default::default(),
        _ => anyhow::bail!("arguments must be an object"),
    };
    req.insert("op".into(), json!(name));
    Ok(Value::Object(req))
}

/// How long a request may take: starting a session waits for the agent to show.
const HOST_WAIT: std::time::Duration = std::time::Duration::from_secs(180);

/// One request to the running host.
async fn ask_host(socket: &Path, req: &Value) -> Result<Value> {
    tokio::time::timeout(HOST_WAIT, ask_host_now(socket, req)).await.map_err(|_| anyhow::anyhow!("The host did not answer in {} s", HOST_WAIT.as_secs()))?
}

async fn ask_host_now(socket: &Path, req: &Value) -> Result<Value> {
    let stream = UnixStream::connect(socket).await.with_context(|| format!("Mau's host is not running here (no {})", socket.display()))?;
    let (r, mut w) = stream.into_split();
    w.write_all(format!("{req}\n").as_bytes()).await?;
    let line = BufReader::new(r).lines().next_line().await?.context("the host hung up")?;
    let mut v: Value = serde_json::from_str(&line)?;
    match v.get_mut("error") {
        Some(e) => anyhow::bail!("{}", e.as_str().unwrap_or("error")),
        None => Ok(v["ok"].take()),
    }
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": required },
        "annotations": { "readOnlyHint": read_only, "destructiveHint": name == "close" },
    })
}

fn tools() -> Vec<Value> {
    let id = json!({ "type": "string", "description": "The session's id from `sessions`." });
    vec![
        tool(
            "sessions",
            "Every agent session on this Mac, grouped by space (a Herdr space, or tmux's group), one line each: id, agent, status (working, idle, waiting for you), time since the last message, unread, title, and for recent, unread or waiting ones the agent's last words. A waiting one also shows its question with choices or a form. `space` lists only the spaces whose name contains it.",
            json!({ "space": { "type": "string" } }),
            &[],
            true,
        ),
        tool(
            "read",
            "A session's last messages (you, agent, tool calls as one line, recaps), with its status and any question it waits on.",
            json!({ "id": id, "last": { "type": "integer", "description": "How many messages, 20 by default, at most 200." } }),
            &["id"],
            true,
        ),
        tool(
            "send",
            "Sends a message to a session as if typed there and submitted. An agent that is working gets it queued or as an interruption, the way its own input does. Text starting with \"!\" (a shell command in Claude) is refused.",
            json!({ "id": id, "text": { "type": "string" } }),
            &["id", "text"],
            false,
        ),
        tool(
            "answer",
            "Answers the question a session waits on: `choice` is a choice's key; for a form, `answers` has one entry per question: `picks`, the numbers of the options picked (as listed, from 1), and optional free `text`. Give `question` as `sessions` or `read` showed it: the answer is refused if the session asks something else by now.",
            json!({
                "id": id,
                "choice": { "type": "string" },
                "question": { "type": "string" },
                "answers": { "type": "array", "items": { "type": "object", "properties": { "picks": { "type": "array", "items": { "type": "integer" } }, "text": { "type": "string" } }, "required": ["picks"] } },
            }),
            &["id"],
            false,
        ),
        tool("stop", "Stops the agent's current turn (Escape).", json!({ "id": id }), &["id"], false),
        tool(
            "new",
            "Starts a session and gives its id. `agent`: claude, codex, codex-app, omp…; `folder`: where it runs (~ allowed); `space`: a Herdr space id from `spaces` (or a session's space_id); `prompt`: its first message.",
            json!({
                "agent": { "type": "string" },
                "folder": { "type": "string" },
                "space": { "type": "string" },
                "prompt": { "type": "string" },
            }),
            &["agent", "folder"],
            false,
        ),
        tool("rename", "Renames a session.", json!({ "id": id, "title": { "type": "string" } }), &["id", "title"], false),
        tool("close", "Closes a session: its pane, or archives a Codex app thread.", json!({ "id": id }), &["id"], false),
        tool("spaces", "Herdr's spaces (id, name, place in its sidebar), for `new`.", json!({}), &[], true),
        tool("folders", "Folders sessions ran in lately, newest first, for `new`.", json!({}), &[], true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn speaks_mcp_and_says_when_the_host_is_away() {
        let away = Path::new("/nonexistent/control.sock");
        let init = answer(away, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).await.unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(answer(away, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.is_none());
        let list = answer(away, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await.unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["sessions", "read", "send", "answer", "stop", "new", "rename", "close", "spaces", "folders"]);
        let call = answer(away, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "sessions" } })).await.unwrap();
        assert_eq!(call["result"]["isError"], true);
        assert!(call["result"]["content"][0]["text"].as_str().unwrap().contains("not running"));
        let unknown = answer(away, &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" })).await.unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn sessions_read_as_short_lines_by_space() {
        let list = json!([
            { "id": "herdr:w1:p1", "agent": "claude", "title": "Refresh fails", "space": "auth", "space_id": "w1", "status": "waiting for you", "minutes_since_last_message": 5, "unread": true, "agent_said_last": "Can I run\nthe migration?", "question": "Run it?", "choices": [{ "key": "1", "label": "Yes" }, { "key": "2", "label": "No" }] },
            { "id": "herdr:w1:p2", "agent": "codex", "title": "Old one", "space": "auth", "space_id": "w1", "status": "idle", "minutes_since_last_message": 6000, "unread": false, "agent_said_last": "Done long ago" },
            { "id": "tmux:%3", "agent": "omp", "title": "Parser", "space": "content", "status": "working", "minutes_since_last_message": 90, "unread": false },
        ]);
        assert_eq!(
            sessions_text(&list, None),
            "## auth (w1)\n- herdr:w1:p1 claude waiting for you 5m unread \"Refresh fails\" — Can I run the migration?\n  asks: Run it?\n  choices: [1] Yes  [2] No\n- herdr:w1:p2 codex idle 4d \"Old one\"\n## content\n- tmux:%3 omp working 1h \"Parser\"\n"
        );
        assert_eq!(sessions_text(&list, Some("cont")), "## content\n- tmux:%3 omp working 1h \"Parser\"\n");
        assert_eq!(sessions_text(&list, Some("crm")), "No space matches \"crm\".");
        // Options are numbered as `answer` takes them, from 1.
        let form = json!([{ "id": "x", "agent": "claude", "title": "t", "space": "s", "status": "waiting for you", "unread": false, "form": [{ "question": "Ship?", "multi": false, "options": ["Yes", "No"] }] }]);
        assert!(sessions_text(&form, None).contains("  form: Ship? — 1) Yes  2) No\n"));
    }

    #[test]
    fn tools_become_control_requests() {
        let req = request("send", json!({ "id": "herdr:w1:p2", "text": "go on" })).unwrap();
        let ask: crate::control::Ask = serde_json::from_value(req).unwrap();
        assert_eq!(ask, crate::control::Ask::Send { id: "herdr:w1:p2".into(), text: "go on".into() });
        assert!(request("leave", json!({})).is_err());
        // Every tool is a request the host knows.
        for t in tools() {
            let name = t["name"].as_str().unwrap();
            let args = match name {
                "read" | "stop" | "close" => json!({ "id": "x" }),
                "send" => json!({ "id": "x", "text": "t" }),
                "answer" => json!({ "id": "x", "choice": "1" }),
                "new" => json!({ "agent": "claude", "folder": "/tmp" }),
                "rename" => json!({ "id": "x", "title": "t" }),
                _ => json!({}),
            };
            serde_json::from_value::<crate::control::Ask>(request(name, args).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
