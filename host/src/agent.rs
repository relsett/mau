//! What differs between the agents we know, in one place: how one takes the answers to its
//! questions, whether a message answers what it asked, whether its transcript says when a
//! turn ends, how a past conversation is picked up, what "/" offers. A new agent is a new
//! `Kind` here (and its transcript reader in `transcript/`); the rest of the host asks.

use std::path::{Path, PathBuf};

use mau_core::proto::{AgentSpec, Named};

use crate::transcript::Kind;

/// How an agent takes the answers to its question form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormInput {
    /// Claude Code: a digit picks an option (and moves on), digits toggle a multiple choice
    /// and → moves on, own words go into its last row; a review tab at the end.
    Keys,
    /// Codex asks without stopping (request_user_input_async) and reads the answers as a
    /// message.
    Message,
    /// Oh My Pi: one question, a list with the cursor on its first option and
    /// "Other (type your own)" last.
    Cursor,
    /// Antigravity shows each page on screen and submits on the last Enter.
    Agy,
}

/// Where an agent's "/" commands come from besides its built-in ones.
pub struct CommandSources {
    /// Markdown files whose names are commands, with the prefix they are typed with.
    pub markdown: Vec<(PathBuf, &'static str)>,
    /// Skill folders (each skill a folder with its SKILL.md).
    pub skills: Vec<PathBuf>,
}

impl Kind {
    pub fn form_input(self) -> FormInput {
        match self {
            Kind::Claude => FormInput::Keys,
            Kind::Codex => FormInput::Message,
            Kind::Omp => FormInput::Cursor,
            Kind::Agy => FormInput::Agy,
            Kind::External => FormInput::Message,
        }
    }

    /// Whether your message, while the agent waits on its question, is the answer it waits
    /// for (Codex) rather than something to send past the question once it is closed.
    pub fn message_answers_question(self) -> bool {
        self == Kind::Codex
    }

    /// How the first row of the agent's input box starts on screen, for the agents that put
    /// text back into it on their own: Claude Code a prompt stopped before it was answered,
    /// Oh My Pi the messages queued for the turn it stopped. A message typed after that text
    /// would be joined to it, so the box is emptied first (see `clear_input_keys`). Codex sends
    /// what was queued at once on Escape and leaves its composer empty.
    pub fn input_box(self) -> Option<&'static str> {
        match self {
            Kind::Claude => Some("❯"),
            Kind::Omp => Some("╰─"),
            Kind::Codex | Kind::Agy | Kind::External => None,
        }
    }

    /// Whether the transcript says when a turn ends, reliably enough to overrule Herdr's
    /// "working" (which stayed on for minutes after Codex's short turns).
    pub fn transcript_ends_turns(self) -> bool {
        self == Kind::Codex
    }

    /// The arguments that pick a past conversation up. The id comes from the phone and goes
    /// on the agent's command line: only one of the agent's own shape gets there (Claude's
    /// session ids, Codex thread ids and Antigravity conversation ids are UUIDs).
    pub fn resume_args(self, id: &str) -> anyhow::Result<Vec<String>> {
        let word = match self {
            Kind::Claude => "--resume",
            Kind::Codex => "resume",
            Kind::Agy => "--conversation",
            Kind::Omp | Kind::External => return Ok(vec![]),
        };
        anyhow::ensure!(is_uuid(id), "not a session id: {id}");
        Ok(vec![word.into(), id.into()])
    }

    /// The built-in commands worth reaching from a phone.
    pub fn commands(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Kind::Claude => CLAUDE,
            Kind::Codex => CODEX,
            Kind::Omp => OMP,
            Kind::Agy => AGY,
            Kind::External => &[],
        }
    }

    /// The user's own commands and skills, for a session in `project`.
    pub fn command_sources(self, project: &Path, home: &Path) -> CommandSources {
        match self {
            Kind::Claude => CommandSources {
                markdown: vec![(project.join(".claude/commands"), ""), (home.join(".claude/commands"), "")],
                skills: vec![project.join(".claude/skills"), home.join(".claude/skills")],
            },
            Kind::Codex => CommandSources { markdown: vec![(home.join(".codex/prompts"), "prompts:")], skills: vec![] },
            Kind::Agy => CommandSources { markdown: vec![], skills: vec![] },
            Kind::Omp => CommandSources { markdown: vec![], skills: vec![project.join(".omp/skills"), home.join(".omp/agent/skills")] },
            Kind::External => CommandSources { markdown: vec![], skills: vec![] },
        }
    }
}

/// The usual effort levels, least first: `/effort` takes them, Codex's `--reasoning` too.
const EFFORTS: &[&str] = &["low", "medium", "high", "max"];

impl Kind {
    /// What the phone may offer for the agent (`Request::Capabilities`), its models aside;
    /// names are keys of `capabilities::WORDS`.
    pub fn spec(self, id: &str) -> AgentSpec {
        let named = |kind: &str, ids: &[&str]| ids.iter().map(|i| Named { id: i.to_string(), name: format!("{kind}.{i}") }).collect();
        let base = AgentSpec {
            id: id.into(),
            name: format!("agent.{id}"),
            starts: true,
            chat: true,
            efforts: named("effort", EFFORTS),
            commands: self.commands().iter().map(|(c, _)| format!("/{c}")).collect(),
            ..AgentSpec::default()
        };
        match self {
            // Claude Code takes `/model` and `/effort` at any time, cycles its permission
            // modes with Shift+Tab (`Request::SetMode`), sends a queued message at once on
            // Ctrl+X Ctrl+S and runs "! command" in its shell.
            Kind::Claude => AgentSpec {
                switch_model: Some("/model {}".into()),
                effort_command: Some("/effort {}".into()),
                modes: named("mode", &["default", "acceptEdits", "plan", "auto"]),
                compact: Some("/compact".into()),
                send_now: true,
                shell: true,
                ..base
            },
            // Codex's `/model` takes a model by name only between turns (without one it opens
            // a menu), and sets the effort through it, the model staying as it is.
            Kind::Codex => AgentSpec {
                switch_model: Some("/model {}".into()),
                idle_only: true,
                effort_command: Some("/model --reasoning={}".into()),
                compact: Some("/compact".into()),
                ..base
            },
            // Antigravity lists each effort as a separate model selector.
            Kind::Agy => AgentSpec {
                switch_model: Some("/model {}".into()),
                idle_only: true,
                efforts: vec![],
                compact: Some("/compact".into()),
                ..base
            },
            // Oh My Pi's `/model` always opens its menu; `/switch` takes a model by name.
            Kind::Omp => AgentSpec { switch_model: Some("/switch {}".into()), idle_only: true, effort_command: Some("/effort {}".into()), ..base },
            Kind::External => AgentSpec { starts: false, efforts: vec![], ..base },
        }
    }
}

const CLAUDE: &[(&str, &str)] = &[
    ("compact", "Summarize the conversation to free context"),
    ("clear", "Start over with an empty context"),
    ("context", "What fills the context"),
    ("model", "Switch the model"),
    ("effort", "Set how hard it thinks"),
    ("review", "Review a pull request"),
    ("security-review", "Review the pending changes for security"),
    ("init", "Write a CLAUDE.md for this project"),
    ("memory", "Edit memory files"),
    ("todos", "The current todo list"),
    ("usage", "Plan usage and limits"),
    ("cost", "What this session cost"),
    ("status", "Version, model, account"),
    ("agents", "Manage subagents"),
    ("mcp", "MCP servers"),
    ("fast", "Toggle fast mode"),
    ("export", "Export the conversation"),
];

const CODEX: &[(&str, &str)] = &[
    ("compact", "Summarize the conversation to free context"),
    ("new", "Start a new conversation"),
    ("model", "Choose the model and reasoning effort"),
    ("approvals", "Choose what Codex may do without asking"),
    ("review", "Review the current changes"),
    ("diff", "Show the git diff"),
    ("status", "Session configuration and token usage"),
    ("init", "Write an AGENTS.md for this project"),
    ("mention", "Mention a file"),
];

const AGY: &[(&str, &str)] = &[
    ("compact", "Compact the conversation"),
    ("model", "Switch the model"),
    ("clear", "Start a new conversation"),
    ("effort", "Set the reasoning effort"),
    ("btw", "Ask a side question"),
];

const OMP: &[(&str, &str)] = &[
    ("compact", "Compact the session context"),
    ("clear", "Clear the context, keeping the session"),
    ("new", "Start a new session"),
    ("model", "Switch the model"),
    ("switch", "Switch the model for this session"),
    ("effort", "Set the thinking effort"),
    ("plan", "Toggle plan mode"),
    ("goal", "Toggle goal mode"),
    ("todo", "The agent's todo list"),
    ("btw", "Ask a side question"),
    ("handoff", "Summarize into a handoff and compact"),
    ("retry", "Retry the last failed turn"),
    ("queue", "Queue a message for after the agent yields"),
    ("jobs", "Background jobs"),
    ("usage", "Provider usage and limits"),
    ("fast", "Toggle fast service"),
    ("rename", "Rename the session"),
    ("export", "Export the session to HTML"),
];

/// How many Ctrl+U presses empty an input box whose first row starts with `marker` on the
/// screen `lines`. Ctrl+U deletes back to the start of a row as shown (a wrapped line takes one
/// per row) and, at the start of a row, the line break before it: two per row, counted from
/// the box down to the bottom of the screen (the footer too: a press too many does nothing),
/// and one more. No box on screen: as for one row. The cursor is where the agent leaves it
/// after Stop, at the end.
pub fn clear_input_keys(lines: &[String], marker: &str) -> usize {
    let rows = lines.iter().rposition(|l| l.trim_start().starts_with(marker)).map_or(1, |at| lines.len() - at);
    (2 * rows + 1).min(CLEAR_MAX)
}

/// The most Ctrl+U presses sent at once (an input box of 40 rows).
const CLEAR_MAX: usize = 81;

/// "8-4-4-4-12" hex digits: a UUID as Claude and Codex write them.
pub(crate) fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_session_id_resumes() {
        let id = "01a0344d-670c-7730-8f13-ca558a6aefd9";
        assert_eq!(Kind::Claude.resume_args(id).unwrap(), ["--resume", id]);
        assert_eq!(Kind::Codex.resume_args(id).unwrap(), ["resume", id]);
        assert_eq!(Kind::Agy.resume_args(id).unwrap(), ["--conversation", id]);
        for bad in ["--dangerously-skip-permissions", "-c", "01a0344d-670c-7730-8f13-ca558a6aefd", "a;b", "", "01a0344d_670c-7730-8f13-ca558a6aefd9"] {
            assert!(Kind::Claude.resume_args(bad).is_err(), "{bad}");
            assert!(Kind::Codex.resume_args(bad).is_err(), "{bad}");
        }
        assert!(Kind::Omp.resume_args("anything").unwrap().is_empty());
    }

    fn rows(s: &str) -> Vec<String> {
        s.lines().map(String::from).collect()
    }

    #[test]
    fn a_stopped_prompt_in_the_box_is_cleared_row_by_row() {
        // Claude Code after Stop: the prompt is back in the box, under the conversation.
        let rule = "─".repeat(40);
        let claude = rows(&format!(
            "❯ an earlier message\n  Interrupted · What should Claude do instead?\n\n{rule}\n❯ Think about a name for the cat,\n  then write a poem\n{rule}\n  Opus 5.5 · proj\n  ⏵⏵ auto mode on (shift+tab to cycle)"
        ));
        let marker = Kind::Claude.input_box().unwrap();
        // Two rows of text, the rule and two footer rows below.
        assert_eq!(clear_input_keys(&claude, marker), 11);
        // Oh My Pi: what was queued for the stopped turn, in the editor at the bottom.
        let omp = rows(" π > model > 📁 ~/proj ▶─2%───┃──1M─\n╰─ and one about birds\n   and fish");
        assert_eq!(clear_input_keys(&omp, Kind::Omp.input_box().unwrap()), 5);
        // No box to see (a stand-in, another screen): one row.
        assert_eq!(clear_input_keys(&rows("FAKE READY\n> work 30"), marker), 3);
        // Never more than the most a box can hold.
        let tall = rows(&format!("❯ a\n{}", "x\n".repeat(200)));
        assert_eq!(clear_input_keys(&tall, marker), CLEAR_MAX);
        assert_eq!(Kind::Codex.input_box(), None);
    }
}
