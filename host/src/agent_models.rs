//! The models a new session can start with, per agent.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mau_core::proto::AgentModel;
use serde_json::Value;

/// Keep independent caches: a slow or missing CLI must not discard the other's models.
struct Catalog {
    command: &'static str,
    parse: fn(&str) -> Vec<AgentModel>,
    kept: Mutex<Option<(Instant, Vec<AgentModel>)>>,
    listing: AtomicBool,
}

static OMP: Catalog = Catalog::new("omp models --json", parse_omp);
static AGY: Catalog = Catalog::new("agy models", parse_agy);

/// Codex Desktop runs the same Codex models under its own agent id.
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
    let (omp, agy) = tokio::join!(OMP.list(wait), AGY.list(wait));
    out.extend(omp);
    out.extend(agy);
    out
}

/// Start both listings while the phone connects.
pub fn warm() {
    OMP.start();
    AGY.start();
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

impl Catalog {
    const fn new(command: &'static str, parse: fn(&str) -> Vec<AgentModel>) -> Self {
        Self { command, parse, kept: Mutex::new(None), listing: AtomicBool::new(false) }
    }

    /// The last good listing while a slow refresh finishes.
    async fn list(&'static self, wait: Duration) -> Vec<AgentModel> {
        self.start();
        let until = Instant::now() + wait;
        while self.listing.load(Ordering::Acquire) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.kept.lock().unwrap().as_ref().map(|(_, list)| list.clone()).unwrap_or_default()
    }

    fn start(&'static self) {
        let fresh = self.kept.lock().unwrap().as_ref().is_some_and(|(at, list)| {
            at.elapsed() < Duration::from_secs(if list.is_empty() { 120 } else { 600 })
        });
        if fresh || self.listing.swap(true, Ordering::AcqRel) {
            return;
        }
        tokio::spawn(async move {
            let run = tokio::process::Command::new(crate::launch::login_shell())
                .args(["-lic", self.command])
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output();
            let list = match tokio::time::timeout(Duration::from_secs(40), run).await {
                Ok(Ok(out)) if out.status.success() => (self.parse)(&String::from_utf8_lossy(&out.stdout)),
                _ => vec![],
            };
            let mut kept = self.kept.lock().unwrap();
            if !list.is_empty() || kept.as_ref().is_none_or(|(_, old)| old.is_empty()) {
                *kept = Some((Instant::now(), list));
            }
            self.listing.store(false, Ordering::Release);
        });
    }
}

/// `agy models` prints one selector and display name per line, separated by a tab.
fn parse_agy(text: &str) -> Vec<AgentModel> {
    text.lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t')?;
            let name = name.trim();
            (plain(id) && !name.is_empty() && !name.contains(char::is_control))
                .then(|| AgentModel { agent: "agy".into(), id: id.into(), name: name.into() })
        })
        .collect()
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

fn plain(m: &str) -> bool {
    !m.is_empty() && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._/~:".contains(c))
}

/// The agent's flags for starting with `model`; none for a name that could be anything else
/// (an option, say: a name never starts with "-").
pub fn flags(agent: &str, model: Option<&str>) -> Vec<String> {
    let Some(m) = model.filter(|m| plain(m)) else {
        return vec![];
    };
    match agent {
        "claude" => vec!["--model".into(), m.into()],
        "codex" => vec!["-m".into(), m.into()],
        "omp" | "agy" => vec![format!("--model={m}")],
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
    fn agy_selectors_are_flag_values() {
        let list = parse_agy("Loading...\ngemini-high\tGemini (High)\n--bad\tBad\nx\t\n");
        assert_eq!(list, [AgentModel { agent: "agy".into(), id: "gemini-high".into(), name: "Gemini (High)".into() }]);
        assert_eq!(flags("agy", Some(&list[0].id)), ["--model=gemini-high"]);
        assert!(flags("agy", Some("--bad")).is_empty());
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
