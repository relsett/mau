//! What the phone is told about this computer's agents and the places sessions run in
//! (`Request::Capabilities`): which agents New Session starts, what Session settings offers
//! for each, the holders' tabs, and every name in each language. The apps draw only this, so
//! a new agent, model, mode or holder is a change here, not a new app.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mau_core::proto::{AgentSpec, Capabilities, Named};

use crate::{sessions::KNOWN_AGENTS, transcript::Kind};

/// How long the answer waits for the model catalogs when not kept (listed when a
/// phone connects): New Session asks again when it opens.
const MODEL_WAIT: Duration = Duration::from_secs(10);

/// The agents New Session can start, when this computer has them.
const STARTS: &[&str] = &["claude", "codex", "omp", "agy"];
/// Which of them this computer has, looked up again after this long (one is installed now and
/// then, and the lookup starts a login shell).
const INSTALLED_FRESH: Duration = Duration::from_secs(60);
/// The lookup's answer and when it came; a failed one is kept too, so a shell that hangs does
/// not hold up each New Session.
static INSTALLED: Mutex<Option<(Instant, Option<Vec<String>>)>> = Mutex::new(None);
/// Printed after the lookup: a shell that did not get that far (its startup ended it, or it has
/// no `command -v`) says nothing about the agents.
const DONE: &str = "mau-lookup-done";

/// The holders (`SessionInfo::backend`) in the order of the list's tabs. The Codex app's is
/// named here before this host has it, so its tab has a name the day it does.
const HOLDERS: &[&str] = &["herdr", "herdr-gui", "codex-app", "tmux"];

/// Every name the phone shows: key, English, Russian (None: as in English). Product names stay
/// as they are written; the rest is short, as the apps' own words (CONTRIBUTING.md).
const WORDS: &[(&str, &str, Option<&str>)] = &[
    ("agent.claude", "Claude", None),
    ("agent.codex", "Codex", None),
    ("agent.codex-app", "Codex app", None),
    ("agent.agy", "Antigravity", None),
    ("agent.omp", "Oh My Pi", None),
    ("agent.opencode", "OpenCode", None),
    ("agent.gemini", "Gemini", None),
    ("agent.pi", "Pi", None),
    ("agent.amp", "Amp", None),
    ("agent.cursor-agent", "Cursor", None),
    ("agent.aider", "Aider", None),
    ("agent.goose", "Goose", None),
    ("agent.droid", "Droid", None),
    // Herdr TUI and Herdr's desktop app run separate agents, so each has its own tab.
    ("holder.herdr", "Herdr TUI", None),
    ("holder.herdr-gui", "Herdr GUI", None),
    ("holder.codex-app", "Codex", None),
    ("holder.tmux", "tmux", None),
    ("mode.default", "Ask", Some("Спрашивать")),
    ("mode.acceptEdits", "Edits", Some("Правки")),
    ("mode.plan", "Plan", Some("План")),
    ("mode.auto", "Auto", Some("Авто")),
    ("effort.low", "Low", Some("Низкое")),
    ("effort.medium", "Medium", Some("Среднее")),
    ("effort.high", "High", Some("Высокое")),
    ("effort.max", "Max", Some("Макс.")),
    // The account's limits (limits.rs).
    ("limit.5h", "5 hours", Some("5 часов")),
    ("limit.1d", "Day", Some("День")),
    ("limit.7d", "Week", Some("Неделя")),
    ("limit.30d", "Month", Some("Месяц")),
    ("count.today", "Tokens today", Some("Токены сегодня")),
    ("count.7d", "Tokens in 7 days", Some("Токены за 7 дней")),
];

/// Whether the phone has words for `key`.
pub fn has_words(key: &str) -> bool {
    WORDS.iter().any(|(k, ..)| *k == key)
}

/// `with_codex_app`: this host has Codex Desktop, so New Session can start a thread there.
pub async fn get(with_codex_app: bool) -> Capabilities {
    let (models, installed) = tokio::join!(crate::agent_models::list(MODEL_WAIT, with_codex_app), installed());
    build(models, with_codex_app, installed.as_deref())
}

/// `installed`: the agents found on this computer; `None` when the lookup failed, and then
/// New Session offers them all, as before.
fn build(models: Vec<mau_core::proto::AgentModel>, with_codex_app: bool, installed: Option<&[String]>) -> Capabilities {
    // The agents New Session starts first, then those only recognised in a pane. Codex
    // Desktop is Codex itself: the same settings, its threads in its own holder. An agent
    // this computer does not have stays named, for its sessions, but is not started.
    let starts: &[&str] = if with_codex_app { &["claude", "codex", "codex-app", "omp", "agy"] } else { STARTS };
    let mut agents: Vec<AgentSpec> = starts
        .iter()
        .filter_map(|id| Kind::of(if *id == "codex-app" { "codex" } else { id }).map(|k| k.spec(id)))
        .map(|mut a| {
            a.models = models.iter().filter(|m| m.agent == a.id).cloned().collect();
            a.starts = a.id == "codex-app" || installed.is_none_or(|list| list.contains(&a.id));
            a
        })
        .collect();
    for id in KNOWN_AGENTS {
        if !agents.iter().any(|a| a.id == *id) {
            agents.push(AgentSpec { id: id.to_string(), name: format!("agent.{id}"), ..AgentSpec::default() });
        }
    }
    let holders = HOLDERS.iter().map(|h| Named { id: h.to_string(), name: format!("holder.{h}") }).collect();
    let mut en = HashMap::new();
    let mut ru = HashMap::new();
    for (key, english, russian) in WORDS {
        en.insert(key.to_string(), english.to_string());
        if let Some(r) = russian {
            ru.insert(key.to_string(), r.to_string());
        }
    }
    Capabilities { agents, holders, words: HashMap::from([("en".to_string(), en), ("ru".to_string(), ru)]), keeps_seen: true }
}

/// The agents of `STARTS` this computer has, as the user's login shell finds them (the
/// agents start in one): kept for `INSTALLED_FRESH`. Tests that start a fake agent have them all.
async fn installed() -> Option<Vec<String>> {
    if std::env::var_os("MAU_AGENT_COMMAND").is_some() {
        return Some(STARTS.iter().map(|a| a.to_string()).collect());
    }
    if let Some((at, list)) = INSTALLED.lock().unwrap().as_ref()
        && at.elapsed() < INSTALLED_FRESH
    {
        return list.clone();
    }
    let shell = crate::launch::login_shell();
    let lookup = format!("command -v {}; echo {DONE}", STARTS.join(" "));
    let run = tokio::process::Command::new(shell).args(["-lic", &lookup]).stdin(std::process::Stdio::null()).kill_on_drop(true).output();
    let list = match tokio::time::timeout(Duration::from_secs(10), run).await {
        Ok(Ok(out)) => found(&String::from_utf8_lossy(&out.stdout)),
        _ => None,
    };
    *INSTALLED.lock().unwrap() = Some((Instant::now(), list.clone()));
    list
}

/// The agents in `command -v`'s answer: a path, an alias (`alias claude=…` in zsh, `alias
/// claude='…'` in bash) or a function's bare name. Whatever else the shell's startup prints is
/// left out. `None` without the line that says the lookup ran to its end.
fn found(text: &str) -> Option<Vec<String>> {
    if !text.lines().any(|l| l.trim() == DONE) {
        return None;
    }
    let names: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter_map(|l| {
            if l.starts_with('/') {
                l.rsplit('/').next()
            } else if let Some(alias) = l.strip_prefix("alias ") {
                alias.split('=').next()
            } else {
                Some(l)
            }
        })
        .collect();
    Some(STARTS.iter().filter(|a| names.contains(a)).map(|a| a.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mau_core::proto::AgentModel;

    #[test]
    fn every_name_has_its_words() {
        let c = build(vec![], true, None);
        let en = &c.words["en"];
        let names = c.agents.iter().flat_map(|a| std::iter::once(&a.name).chain(a.modes.iter().map(|m| &m.name)).chain(a.efforts.iter().map(|e| &e.name)));
        for name in names.chain(c.holders.iter().map(|h| &h.name)) {
            assert!(en.contains_key(name), "no words for {name}");
        }
        for key in c.words["ru"].keys() {
            assert!(en.contains_key(key), "{key} only in Russian");
        }
    }

    #[test]
    fn agents_and_their_models() {
        let models = vec![
            AgentModel { agent: "codex".into(), id: "gpt".into(), name: "GPT".into() },
            AgentModel { agent: "claude".into(), id: "opus".into(), name: "Opus".into() },
        ];
        let c = build(models.clone(), false, None);
        let ids: Vec<_> = c.agents.iter().filter(|a| a.starts).map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["claude", "codex", "omp", "agy"]);
        assert!(c.agents.iter().any(|a| a.id == "codex-app" && !a.starts), "named, for its sessions");
        let with_app = build(models.clone(), true, None);
        let ids: Vec<_> = with_app.agents.iter().filter(|a| a.starts).map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["claude", "codex", "codex-app", "omp", "agy"]);
        assert_eq!(with_app.agents[2].effort_command.as_deref(), Some("/model --reasoning={}"));
        let codex = &c.agents[1];
        assert_eq!(codex.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gpt"]);
        assert!(codex.idle_only && !codex.send_now && codex.modes.is_empty());
        let claude = &c.agents[0];
        assert!(claude.send_now && claude.shell && claude.modes[0].id == "default");
        assert_eq!(c.agents[2].switch_model.as_deref(), Some("/switch {}"));
        let agy = &c.agents[3];
        assert!(agy.chat && agy.idle_only && agy.efforts.is_empty() && agy.modes.is_empty());
        assert_eq!(agy.switch_model.as_deref(), Some("/model {}"));
        assert_eq!(c.words["en"][&agy.name], "Antigravity");
        assert!(c.agents.iter().any(|a| a.id == "gemini" && !a.starts && !a.chat));
        assert_eq!(c.holders.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), HOLDERS);
    }

    #[test]
    fn only_the_agents_this_computer_has_start() {
        let starting = |c: Capabilities| c.agents.iter().filter(|a| a.starts).map(|a| a.id.clone()).collect::<Vec<_>>();
        let c = build(vec![], true, Some(&["codex".to_string()]));
        assert_eq!(starting(c.clone()), ["codex", "codex-app"]);
        assert!(c.agents.iter().any(|a| a.id == "claude" && !a.starts && a.chat), "named, for its sessions");
        assert_eq!(starting(build(vec![], false, Some(&[]))), Vec::<String>::new());
        assert_eq!(starting(build(vec![], true, Some(&[]))), ["codex-app"], "Codex Desktop brings its own");
    }

    #[test]
    fn what_command_v_finds() {
        let text = format!("Agent pid 75217\n/opt/homebrew/bin/claude\nalias omp='bun x omp'\n/usr/local/bin/codexx\n{DONE}\n");
        assert_eq!(found(&text).unwrap(), ["claude", "omp"]);
        assert_eq!(found(&format!("alias claude=/Users/me/.claude/local/claude\ncodex\n{DONE}")).unwrap(), ["claude", "codex"]);
        assert_eq!(found(&format!("/home/me/.local/bin/agy\n{DONE}")).unwrap(), ["agy"]);
        assert_eq!(found(DONE).unwrap(), Vec::<String>::new(), "none here");
        assert_eq!(found(""), None, "the shell never got to the lookup");
        assert_eq!(found("/opt/homebrew/bin/claude\n"), None, "nor to its end");
    }
}
