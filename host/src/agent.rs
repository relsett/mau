//! What differs between the agents we know, in one place: how one takes the answers to its
//! questions, whether a message answers what it asked, whether its transcript says when a
//! turn ends, how a past conversation is picked up, what "/" offers. A new agent is a new
//! `Kind` here (and its transcript reader in `transcript/`); the rest of the host asks.

use std::path::{Path, PathBuf};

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
        }
    }

    /// Whether your message, while the agent waits on its question, is the answer it waits
    /// for (Codex) rather than something to send past the question once it is closed.
    pub fn message_answers_question(self) -> bool {
        self == Kind::Codex
    }

    /// Whether the transcript says when a turn ends, reliably enough to overrule Herdr's
    /// "working" (which stayed on for minutes after Codex's short turns).
    pub fn transcript_ends_turns(self) -> bool {
        self == Kind::Codex
    }

    /// The arguments that pick a past conversation up. The id comes from the phone and goes
    /// on the agent's command line: only one of the agent's own shape gets there (Claude's
    /// session ids and Codex's thread ids are both UUIDs), so it can never be an option.
    pub fn resume_args(self, id: &str) -> anyhow::Result<Vec<String>> {
        let word = match self {
            Kind::Claude => "--resume",
            Kind::Codex => "resume",
            Kind::Omp => return Ok(vec![]),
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
            Kind::Omp => CommandSources { markdown: vec![], skills: vec![project.join(".omp/skills"), home.join(".omp/agent/skills")] },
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

/// "8-4-4-4-12" hex digits: a UUID as Claude and Codex write them.
fn is_uuid(s: &str) -> bool {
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
        for bad in ["--dangerously-skip-permissions", "-c", "01a0344d-670c-7730-8f13-ca558a6aefd", "a;b", "", "01a0344d_670c-7730-8f13-ca558a6aefd9"] {
            assert!(Kind::Claude.resume_args(bad).is_err(), "{bad}");
            assert!(Kind::Codex.resume_args(bad).is_err(), "{bad}");
        }
        assert!(Kind::Omp.resume_args("anything").unwrap().is_empty());
    }
}
