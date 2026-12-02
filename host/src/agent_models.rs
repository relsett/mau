//! The models a new session can start with, per agent.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mau_core::proto::AgentModel;
use serde_json::Value;

/// Oh My Pi's catalog takes seconds to list: kept this long.
const OMP_FRESH: Duration = Duration::from_secs(600);
/// No catalog (no Oh My Pi here, or it failed): not asked again for this long, so a phone
/// connecting does not start a login shell each time.
const OMP_NONE_FRESH: Duration = Duration::from_secs(120);
static OMP: Mutex<Option<(Instant, Vec<AgentModel>)>> = Mutex::new(None);
/// A listing of Oh My Pi's catalog is running: one at a time.
static LISTING: AtomicBool = AtomicBool::new(false);

/// Every agent's models; Oh My Pi's waited for at most `wait` when they are not kept. Codex
/// Desktop runs the same Codex models under its own agent id.
pub async fn list(wait: Duration, with_codex_app: bool) -> Vec<AgentModel> {
    let mut out = claude();
    let codex = codex();
    if with_codex_app {
        out.extend(codex.iter().map(|m| AgentModel {
            agent: "codex-app".into(),
            id: m.id.clone(),
            name: m.name.clone(),
        }));
    }
    out.extend(codex);
    out.extend(omp(wait).await);
    out
}

/// Starts listing Oh My Pi's catalog unless it is kept, so a phone that has just connected
/// finds it ready.
pub fn warm() {
    if !fresh() {
        start_listing();
    }
}

fn fresh() -> bool {
    OMP.lock().unwrap().as_ref().is_some_and(|(at, list)| at.elapsed() < if list.is_empty() { OMP_NONE_FRESH } else { OMP_FRESH })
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

/// Oh My Pi's models: the kept ones while fresh, else a new listing waited for at most `wait`
/// (it goes on in the background and is kept for the next ask); the old ones meanwhile.
async fn omp(wait: Duration) -> Vec<AgentModel> {
    let until = Instant::now() + wait;
    if !fresh() {
        start_listing();
        while LISTING.load(Ordering::Acquire) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    OMP.lock().unwrap().as_ref().map(|(_, list)| list.clone()).unwrap_or_default()
}

fn start_listing() {
    if LISTING.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::spawn(async {
        let list = list_omp().await;
        // An empty listing does not replace a catalog kept before (a slow or failed run).
        let mut kept = OMP.lock().unwrap();
        if !list.is_empty() || kept.as_ref().is_none_or(|(_, old)| old.is_empty()) {
            *kept = Some((Instant::now(), list));
        }
        drop(kept);
        LISTING.store(false, Ordering::Release);
    });
}

/// `omp models --json`, chat models only, through a login shell for the user's PATH.
async fn list_omp() -> Vec<AgentModel> {
    let shell = crate::launch::login_shell();
    let run = tokio::process::Command::new(shell).args(["-lic", "omp models --json"]).kill_on_drop(true).output();
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(40), run).await else { return vec![] };
    parse_omp(&String::from_utf8_lossy(&out.stdout))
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
