//! The models a new session can start with, per agent.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use mau_core::proto::AgentModel;
use serde_json::Value;

/// Oh My Pi's catalog takes seconds to list: kept this long.
const OMP_FRESH: Duration = Duration::from_secs(600);
static OMP: Mutex<Option<(Instant, Vec<AgentModel>)>> = Mutex::new(None);

pub async fn list() -> Vec<AgentModel> {
    let mut out = claude();
    out.extend(codex());
    out.extend(omp().await);
    out
}

fn claude() -> Vec<AgentModel> {
    [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]
        .into_iter()
        .map(|(id, name)| AgentModel { agent: "claude".into(), id: id.into(), name: name.into() })
        .collect()
}

/// Codex keeps the models it offers in ~/.codex/models_cache.json.
fn codex() -> Vec<AgentModel> {
    let Ok(text) = std::fs::read_to_string(crate::paths::codex_home().join("models_cache.json")) else { return vec![] };
    parse_codex(&text)
}

fn parse_codex(text: &str) -> Vec<AgentModel> {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return vec![] };
    let mut list: Vec<(i64, AgentModel)> = v
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("visibility").and_then(Value::as_str) == Some("list"))
        .filter_map(|m| {
            let id = m.get("slug")?.as_str()?.to_string();
            let name = m.get("display_name").and_then(Value::as_str).unwrap_or(&id).to_string();
            Some((m.get("priority").and_then(Value::as_i64).unwrap_or(999), AgentModel { agent: "codex".into(), id, name }))
        })
        .collect();
    list.sort_by_key(|(p, _)| *p);
    list.into_iter().map(|(_, m)| m).collect()
}

/// `omp models --json`, chat models only, through a login shell for the user's PATH.
async fn omp() -> Vec<AgentModel> {
    if let Some((at, list)) = OMP.lock().unwrap().as_ref()
        && at.elapsed() < OMP_FRESH
    {
        return list.clone();
    }
    let shell = crate::launch::login_shell();
    let run = tokio::process::Command::new(shell).args(["-lic", "omp models --json"]).kill_on_drop(true).output();
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(40), run).await else { return vec![] };
    let list = parse_omp(&String::from_utf8_lossy(&out.stdout));
    if !list.is_empty() {
        *OMP.lock().unwrap() = Some((Instant::now(), list.clone()));
    }
    list
}

fn parse_omp(text: &str) -> Vec<AgentModel> {
    let Some(start) = text.find('{') else { return vec![] };
    let Ok(v) = serde_json::from_str::<Value>(&text[start..]) else { return vec![] };
    v.get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("kind").and_then(Value::as_str).is_none_or(|k| k == "chat"))
        .filter_map(|m| {
            let id = m.get("selector").or_else(|| m.get("id"))?.as_str()?.to_string();
            let name = m.get("name").and_then(Value::as_str).unwrap_or(&id).to_string();
            Some(AgentModel { agent: "omp".into(), id, name })
        })
        .collect()
}

/// The agent's flags for starting with `model`; none for a name that could be anything else
/// (an option, say: a name never starts with "-").
pub fn flags(agent: &str, model: Option<&str>) -> Vec<String> {
    let plain = |m: &&str| !m.is_empty() && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._/~:".contains(c));
    let Some(m) = model.filter(plain) else {
        return vec![];
    };
    match agent {
        "claude" => vec!["--model".into(), m.into()],
        "codex" => vec!["-m".into(), m.into()],
        "omp" => vec![format!("--model={m}")],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_lists_visible_models_in_order() {
        let text = r#"{"models":[{"slug":"b","display_name":"B","visibility":"list","priority":2},{"slug":"h","visibility":"hide","priority":0},{"slug":"a","display_name":"A","visibility":"list","priority":1}]}"#;
        let ids: Vec<_> = parse_codex(text).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn omp_reads_selectors() {
        let text = r#"note before
{"models":[{"provider":"openrouter","kind":"chat","id":"x/y","selector":"openrouter/x/y","name":"Y"},{"kind":"embedding","id":"e","selector":"p/e","name":"E"}]}"#;
        let list = parse_omp(text);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), list[0].name.as_str()), ("openrouter/x/y", "Y"));
    }

    #[test]
    fn flags_per_agent() {
        assert_eq!(flags("claude", Some("opus")), ["--model", "opus"]);
        assert_eq!(flags("codex", Some("gpt-6-sol")), ["-m", "gpt-6-sol"]);
        assert_eq!(flags("omp", Some("openrouter/~anthropic/claude-fable-latest")), ["--model=openrouter/~anthropic/claude-fable-latest"]);
        assert!(flags("claude", Some("x; rm -rf ~")).is_empty());
        assert!(flags("claude", Some("--dangerously-skip-permissions")).is_empty());
        assert!(flags("codex", Some("-c")).is_empty());
        assert!(flags("claude", None).is_empty());
    }
}
