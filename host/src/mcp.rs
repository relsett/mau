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
    let r = match request(name, args) {
        Ok(req) => ask_host(socket, &req).await,
        Err(e) => Err(e),
    };
    match r {
        Ok(v) => json!({ "content": [{ "type": "text", "text": text(&v) }] }),
        Err(e) => json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true }),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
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

/// One request to the running host.
async fn ask_host(socket: &Path, req: &Value) -> Result<Value> {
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
            "Every agent session on this Mac: id, agent, title, folder, space (its Herdr space or tmux group), status (working, idle, waiting for you), minutes since the last message, unread, and the last thing each side said. A session waiting for you also has its question with choices or a form.",
            json!({}),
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
            "Sends a message to a session as if typed there and submitted. An agent that is working gets it queued or as an interruption, the way its own input does.",
            json!({ "id": id, "text": { "type": "string" } }),
            &["id", "text"],
            false,
        ),
        tool(
            "answer",
            "Answers the question a session waits on: `choice` is a choice's key; for a form, `answers` has one entry per question: `picks`, the 0-based options picked, and optional free `text`.",
            json!({
                "id": id,
                "choice": { "type": "string" },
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
