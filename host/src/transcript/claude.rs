//! Claude Code's transcripts: ~/.claude/projects/<cwd slug>/<session id>.jsonl, one entry per
//! line, each part of an assistant message on a line of its own.

use mau_core::proto::{BgTask, PlanStep, Role, StepState, ToolState};
use serde_json::Value;

use super::{P, PLAN_TOOLS, TailMeta, between, clip_output, edited_file, first_line, form_of, push_user, step_state, tool_detail, tool_summary, ts};

pub(super) fn items(v: &Value, sub: bool) -> Vec<P> {
    let at = ts(v);
    // Compact summaries are long machine text; the compact_boundary entry already shows a note.
    let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    if (flag("isSidechain") && !sub) || flag("isMeta") || flag("isCompactSummary") || flag("isVisibleInTranscriptOnly") {
        return vec![];
    }
    let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
    let content = v.pointer("/message/content");
    // Newer Claude Code marks who wrote a "user" entry; background-task notifications and the
    // like are written as user turns but come from the harness, not the person.
    let human = v.pointer("/origin/kind").and_then(Value::as_str).is_none_or(|k| k == "human");
    let mut out = Vec::new();
    match (kind, content) {
        ("user", Some(Value::String(s))) => push_user(&mut out, s, human, at),
        ("user", Some(Value::Array(parts))) => {
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") => push_user(&mut out, p.get("text").and_then(Value::as_str).unwrap_or_default(), human, at),
                    Some("tool_result") => {
                        let Some(key) = p.get("tool_use_id").and_then(Value::as_str) else { continue };
                        let failed = p.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        let text = match p.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(a)) => {
                                a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
                            }
                            _ => String::new(),
                        };
                        out.push(P::result(key.into(), failed, clip_output(&text), at));
                    }
                    _ => {}
                }
            }
        }
        ("assistant", Some(Value::Array(parts))) => {
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let t = p.get("text").and_then(Value::as_str).unwrap_or_default().trim();
                        if !t.is_empty() {
                            out.push(P::new(Role::Assistant, t.to_string(), None, at));
                        }
                    }
                    Some("tool_use") => {
                        let name = p.get("name").and_then(Value::as_str).unwrap_or("tool");
                        if PLAN_TOOLS.contains(&name) {
                            continue;
                        }
                        // A subagent hands its result back through a tool: that is its reply.
                        if name == "SubagentHandback" {
                            let t = p.pointer("/input/message").and_then(Value::as_str).unwrap_or_default().trim();
                            if !t.is_empty() {
                                out.push(P::new(Role::Assistant, t.to_string(), None, at));
                            }
                            continue;
                        }
                        let input = p.get("input").cloned().unwrap_or(Value::Null);
                        let key = p.get("id").and_then(Value::as_str).map(String::from);
                        let mut call = P::tool(tool_summary(name, &input), Some(tool_detail(name, &input)), at, name, key.clone(), ToolState::Running, None);
                        if matches!(name, "Agent" | "Task") {
                            call.tool.as_mut().unwrap().agent = key;
                        }
                        if let Some(f) = edited_file(name, &input) {
                            call.tool.as_mut().unwrap().files = vec![f];
                        }
                        out.push(call);
                    }
                    _ => {}
                }
            }
        }
        // A message typed while the agent was busy: Claude Code queues it and hands it to the
        // running turn as an attachment instead of writing a user entry.
        ("attachment", _) => {
            let a = v.get("attachment").unwrap_or(&Value::Null);
            let human = a.pointer("/origin/kind").and_then(Value::as_str).is_none_or(|k| k == "human");
            if a.get("type").and_then(Value::as_str) == Some("queued_command") && human {
                let text = match a.get("prompt") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(parts)) => {
                        parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
                    }
                    _ => String::new(),
                };
                push_user(&mut out, &text, true, at);
            }
        }
        // What Claude shows when you come back to a session after a while.
        ("system", _) if v.get("subtype").and_then(Value::as_str) == Some("away_summary") => {
            let t = v.get("content").and_then(Value::as_str).unwrap_or_default().trim();
            if !t.is_empty() {
                out.push(P::new(Role::Recap, t.to_string(), None, at));
            }
        }
        ("system", _) if v.get("subtype").and_then(Value::as_str) == Some("compact_boundary") => {
            out.push(P::new(Role::Note, "Context compacted".into(), None, at));
        }
        _ => {}
    }
    out
}

impl TailMeta {
    pub(super) fn claude(&mut self, v: &Value) {
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return;
        }
        self.background_notice(v);
        if v.get("type").and_then(Value::as_str) == Some("user") {
            self.background_started(v);
            // The form got its answer (or was cancelled), or you wrote something else instead
            // (a resumed session, say): it no longer waits.
            if let Some((id, _)) = &self.ask {
                let content = v.pointer("/message/content");
                let answered = content
                    .and_then(Value::as_array)
                    .is_some_and(|parts| parts.iter().any(|p| p.get("tool_use_id").and_then(Value::as_str) == Some(id)));
                let human = v.pointer("/origin/kind").and_then(Value::as_str).is_none_or(|k| k == "human")
                    && v.get("isMeta").and_then(Value::as_bool) != Some(true);
                let text = match content {
                    Some(Value::String(t)) => !t.trim().is_empty(),
                    Some(Value::Array(parts)) => parts.iter().any(|p| p.get("type").and_then(Value::as_str) == Some("text")),
                    _ => false,
                };
                if answered || (human && text) {
                    self.ask = None;
                }
            }
            return;
        }
        if v.get("type").and_then(Value::as_str) != Some("assistant") {
            return;
        }
        let Some(m) = v.get("message") else { return };
        if let Some(model) = m.get("model").and_then(Value::as_str).filter(|m| m.starts_with("claude")) {
            self.model = Some(model.to_string());
        }
        if let Some(u) = m.get("usage") {
            let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
            let total = n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens") + n("output_tokens");
            if total > 0 {
                self.context = Some(total);
            }
        }
        for p in m.get("content").and_then(Value::as_array).into_iter().flatten() {
            if p.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let input = p.get("input").unwrap_or(&Value::Null);
            let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
            let kind = match name {
                "Bash" => Some("command"),
                "Monitor" => Some("monitor"),
                "Agent" | "Task" => Some("agent"),
                _ => None,
            };
            if let (Some(kind), Some(id)) = (kind, p.get("id").and_then(Value::as_str)) {
                let text = [s("description"), s("command")].into_iter().find(|t| !t.trim().is_empty()).unwrap_or_default();
                let command = Some(s("command")).filter(|c| !c.trim().is_empty()).map(|c| c.chars().take(2000).collect());
                self.launches.insert(id.to_string(), (first_line(&text, 120), kind, command));
                if self.launches.len() > 500 {
                    self.launches.clear();
                }
            }
            if matches!(name, "TaskStop" | "KillShell" | "KillBash") {
                let task = [s("task_id"), s("shell_id")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
                if let Some(call) = self.task_ids.remove(&task) {
                    self.background.retain(|(i, _)| *i != call);
                }
            }
            match name {
                "AskUserQuestion" => {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                    self.ask = form_of(input).map(|f| (id, f));
                }
                "TodoWrite" => {
                    self.plan = input
                        .get("todos")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(i, t)| {
                            let state = step_state(t.get("status").and_then(Value::as_str).unwrap_or_default());
                            let text = t.get(if state == StepState::Active { "activeForm" } else { "content" }).and_then(Value::as_str);
                            let text = text.or_else(|| t.get("content").and_then(Value::as_str)).unwrap_or_default();
                            ((i + 1).to_string(), PlanStep { text: text.to_string(), state })
                        })
                        .collect();
                }
                "TaskCreate" => {
                    // Claude numbers tasks 1, 2, 3… in the order they are created.
                    let id = (self.plan.iter().filter_map(|(id, _)| id.parse::<u64>().ok()).max().unwrap_or(0) + 1).to_string();
                    self.plan.push((id, PlanStep { text: s("subject"), state: StepState::Pending }));
                }
                "TaskUpdate" => {
                    let id = match input.get("taskId") {
                        Some(Value::String(x)) => x.clone(),
                        Some(Value::Number(x)) => x.to_string(),
                        _ => continue,
                    };
                    let status = s("status");
                    if status == "deleted" {
                        self.plan.retain(|(i, _)| *i != id);
                        continue;
                    }
                    if let Some((_, step)) = self.plan.iter_mut().find(|(i, _)| *i == id) {
                        if !status.is_empty() {
                            step.state = step_state(&status);
                        }
                        if !s("subject").is_empty() {
                            step.text = s("subject");
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// A call's result says it went to the background.
    fn background_started(&mut self, v: &Value) {
        let Some(parts) = v.pointer("/message/content").and_then(Value::as_array) else { return };
        for p in parts {
            let Some(id) = p.get("tool_use_id").and_then(Value::as_str) else { continue };
            let Some((text, kind, command)) = self.launches.remove(id) else { continue };
            let out = match p.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            // Claude Code's own words, at the start of the result (not a command that printed them).
            let out = out.trim_start();
            let task = if out.starts_with("Command running in background with ID:") {
                between(out, "with ID:", ".")
            } else if out.starts_with("Monitor started (task") {
                between(out, "(task", ",")
            } else if out.starts_with("Async agent launched") {
                // "agentId: <id> (…)": the id is the word after the colon.
                out.split_once("agentId:").and_then(|(_, rest)| rest.split_whitespace().next())
            } else {
                continue;
            };
            if !self.background.iter().any(|(i, _)| i == id) {
                let task = task.unwrap_or_default().to_string();
                // Commands say where their output goes; watchers write next to them by task id.
                let output = out
                    .split_once("Output is being written to:")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .map(|p| p.trim_end_matches('.').to_string())
                    .filter(|p| !p.is_empty());
                self.task_ids.insert(task.clone(), id.to_string());
                self.background.push((
                    id.to_string(),
                    BgTask { text, kind: kind.into(), since_ms: ts(v), call: id.to_string(), output: output.or(Some(format!("task:{task}"))), command },
                ));
            }
        }
    }

    /// Claude Code's notice that a background task ended (a queued notification, or the turn
    /// it starts): `<task-notification>` naming the call, with a final status.
    fn background_notice(&mut self, v: &Value) {
        if self.background.is_empty() {
            return;
        }
        let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
        let from_harness = match kind {
            "queue-operation" => true,
            "attachment" => v.pointer("/attachment/type").and_then(Value::as_str) == Some("queued_command"),
            "user" => v.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification"),
            _ => false,
        };
        if !from_harness {
            return;
        }
        let text = v.to_string();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("<task-notification>") {
            rest = &rest[at + 19..];
            let block = rest.split("</task-notification>").next().unwrap_or(rest);
            // Named by its call or by its task id (a watcher that timed out has only the latter).
            let call = between(block, "<tool-use-id>", "</tool-use-id>")
                .map(String::from)
                .or_else(|| between(block, "<task-id>", "</task-id>").and_then(|t| self.task_ids.get(t).cloned()));
            let ended = between(block, "<status>", "</status>").is_some() || block.contains("Monitor expired") || block.contains("stream ended");
            if let (Some(call), true) = (call, ended) {
                self.background.retain(|(i, _)| *i != call);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Kind;
    use serde_json::json;

    fn claude_user(entry: Value) -> Vec<P> {
        items(&entry, false)
    }

    #[test]
    fn claude_harness_messages() {
        let n = claude_user(json!({"type":"user","origin":{"kind":"task-notification"},
            "message":{"content":"<task-notification>\n<task-id>x</task-id>\n<summary>Agent \"Review\" completed</summary>\n</task-notification>"}}));
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].role, Role::Note);
        assert_eq!(n[0].text, "Agent \"Review\" completed");
        assert!(claude_user(json!({"type":"user","origin":{"kind":"coordinator"},"message":{"content":"do this"}})).is_empty());
        let b = claude_user(json!({"type":"user","message":{"content":"<bash-input>ls</bash-input>"}}));
        assert_eq!((b[0].role, b[0].text.as_str()), (Role::User, "! ls"));
        let o = claude_user(json!({"type":"user","message":{"content":"<bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>"}}));
        assert_eq!((o[0].role, o[0].text.as_str()), (Role::Tool, "a"));
        let p = claude_user(json!({"type":"user","origin":{"kind":"human"},"message":{"content":"<pasted_content id=\"ab\">\nhello\n</pasted_content>\nfix it"}}));
        assert_eq!(p[0].text, "hello\n\nfix it");
        let i = claude_user(json!({"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}));
        assert_eq!(i[0].role, Role::Note);
    }

    #[test]
    fn edits_name_their_file() {
        let v = json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"/p/src/a.rs","old_string":"x","new_string":"y"}}]}});
        let items = items(&v, false);
        assert_eq!(items[0].tool.as_ref().unwrap().files, ["/p/src/a.rs"]);
    }

    #[test]
    fn queued_messages_are_the_users() {
        let q = claude_user(json!({"type":"attachment","attachment":{"type":"queued_command",
            "prompt":"scroll button needs two taps","origin":{"kind":"human"},"commandMode":"prompt"}}));
        assert_eq!((q[0].role, q[0].text.as_str()), (Role::User, "scroll button needs two taps"));
        let n = claude_user(json!({"type":"attachment","attachment":{"type":"queued_command",
            "prompt":"<task-notification>x</task-notification>","origin":{"kind":"task-notification"}}}));
        assert!(n.is_empty());
        assert!(claude_user(json!({"type":"attachment","attachment":{"type":"hook_success"}})).is_empty());
    }

    #[test]
    fn claude_todos_and_tasks() {
        let use_ = |name: &str, input: Value| json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":name,"input":input}]}});
        let mut m = TailMeta::default();
        m.read(Kind::Claude, &use_("TodoWrite", json!({"todos":[{"content":"Fix","activeForm":"Fixing","status":"in_progress"},{"content":"Test","activeForm":"Testing","status":"pending"}]})));
        assert_eq!(m.plan.iter().map(|(_, s)| s.text.as_str()).collect::<Vec<_>>(), ["Fixing", "Test"]);
        let mut m = TailMeta::default();
        m.read(Kind::Claude, &use_("TaskCreate", json!({"subject":"One"})));
        m.read(Kind::Claude, &use_("TaskCreate", json!({"subject":"Two"})));
        m.read(Kind::Claude, &use_("TaskUpdate", json!({"taskId":"2","status":"completed"})));
        m.read(Kind::Claude, &use_("TaskUpdate", json!({"taskId":"1","status":"deleted"})));
        assert_eq!(m.plan.iter().map(|(_, s)| (s.text.as_str(), s.state)).collect::<Vec<_>>(), [("Two", StepState::Done)]);
        // Plan tools stay out of the chat.
        assert!(items(&use_("TaskCreate", json!({"subject":"One"})), false).is_empty());
    }

    #[test]
    fn question_form_pending_until_answered() {
        let ask = json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{"questions":[
            {"question":"Which color?","header":"Color","multiSelect":false,"options":[{"label":"Red","description":"r"},{"label":"Blue","description":"b"}]},
            {"question":"Which sizes?","header":"Sizes","multiSelect":true,"options":[{"label":"S","description":"Small"}]}]}}]}});
        let mut m = TailMeta::default();
        m.read(Kind::Claude, &ask);
        let f = &m.ask.as_ref().unwrap().1;
        assert_eq!(f.questions.len(), 2);
        assert!(f.questions[1].multi && !f.questions[0].multi);
        assert_eq!(f.questions[0].options[1].label, "Blue");
        m.read(Kind::Claude, &json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"other","content":"x"}]}}));
        assert!(m.ask.is_some());
        m.read(Kind::Claude, &json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q1","content":"answered"}]}}));
        assert!(m.ask.is_none());
        // Claude writes each part of a message as a line of its own: a part after the
        // question does not answer it.
        m.read(Kind::Claude, &ask);
        m.read(Kind::Claude, &json!({"type":"assistant","message":{"content":[{"type":"text","text":"Pick one."}]}}));
        assert!(m.ask.is_some());
        // A question left open (the session was resumed) closes once you write something else.
        m.read(Kind::Claude, &json!({"type":"user","isMeta":true,"message":{"content":"<system-reminder>x</system-reminder>"}}));
        assert!(m.ask.is_some());
        m.read(Kind::Claude, &json!({"type":"user","message":{"content":"never mind, do X"}}));
        assert!(m.ask.is_none());
    }

    #[test]
    fn claude_background_tasks() {
        let mut m = TailMeta::default();
        let use_ = |id: &str, name: &str, input: Value| json!({"type":"assistant","timestamp":"2026-11-07T08:00:00.000Z","message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}});
        let result = |id: &str, text: &str| json!({"type":"user","timestamp":"2026-11-07T08:00:01.000Z","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":text}]}});
        m.read(Kind::Claude, &use_("t1", "Bash", json!({"command":"scripts/test-ios","description":"Run the UI tests","run_in_background":true})));
        m.read(Kind::Claude, &result("t1", "Command running in background with ID: b1. Output is being written to: /tmp/x"));
        m.read(Kind::Claude, &use_("t2", "Bash", json!({"command":"ls","description":"List"})));
        m.read(Kind::Claude, &result("t2", "a\nb"));
        m.read(Kind::Claude, &use_("t3", "Monitor", json!({"command":"until …","description":"Wait for the suite"})));
        m.read(Kind::Claude, &result("t3", "Monitor started (task m1, expires in 5m)"));
        let texts = |m: &TailMeta| m.background.iter().map(|(_, b)| (b.text.clone(), b.kind.clone())).collect::<Vec<_>>();
        assert_eq!(texts(&m), [("Run the UI tests".to_string(), "command".to_string()), ("Wait for the suite".to_string(), "monitor".to_string())]);
        assert_eq!(m.background[0].1.output.as_deref(), Some("/tmp/x"));
        assert_eq!(m.background[0].1.call, "t1");
        assert_eq!(m.background[1].1.output.as_deref(), Some("task:m1"));
        // Someone quoting a notification is not one.
        m.read(Kind::Claude, &json!({"type":"user","message":{"content":"<task-notification><tool-use-id>t1</tool-use-id><status>completed</status></task-notification>"}}));
        assert_eq!(m.background.len(), 2);
        // Claude Code's own notice ends it.
        m.read(Kind::Claude, &json!({"type":"queue-operation","content":"<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>t1</tool-use-id>\n<status>completed</status>\n</task-notification>"}));
        assert_eq!(texts(&m), [("Wait for the suite".to_string(), "monitor".to_string())]);
        m.read(Kind::Claude, &json!({"type":"user","origin":{"kind":"task-notification"},"message":{"content":"<task-notification><tool-use-id>t3</tool-use-id><status>completed</status></task-notification>"}}));
        assert!(m.background.is_empty());
        // A watcher that times out says so with its task id only.
        m.read(Kind::Claude, &use_("t4", "Monitor", json!({"description":"Wait again"})));
        m.read(Kind::Claude, &result("t4", "Monitor started (task m2, expires in 5m)"));
        assert_eq!(m.background.len(), 1);
        m.read(Kind::Claude, &json!({"type":"queue-operation","content":"<task-notification>\n<task-id>m2</task-id>\n<summary>Monitor event</summary>\n<event>[Monitor expired after 5m with no events delivered.]</event>\n</task-notification>"}));
        assert!(m.background.is_empty());
        // An agent that handed its report back is said to have ended by its id alone.
        m.read(Kind::Claude, &use_("t5", "Agent", json!({"description":"Port the list","run_in_background":true})));
        m.read(Kind::Claude, &result("t5", "Async agent launched successfully. (internal)\nagentId: a2cf (internal ID)\nThe agent is working in the background."));
        assert_eq!(texts(&m), [("Port the list".to_string(), "agent".to_string())]);
        m.read(Kind::Claude, &json!({"type":"attachment","attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>a2cf</task-id>\n<status>completed</status>\n<summary>Agent \"Port the list\" finished</summary>\n</task-notification>"}}));
        assert!(m.background.is_empty());
    }

    #[test]
    fn claude_recap() {
        let v = json!({"type":"system","subtype":"away_summary","content":"Fixed the login test; waiting for your review.","timestamp":"2026-11-06T18:42:32.666Z"});
        let items = items(&v, false);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].role, Role::Recap);
        assert_eq!(items[0].text, "Fixed the login test; waiting for your review.");
    }
}
