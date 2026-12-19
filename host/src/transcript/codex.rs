//! Codex's rollouts: ~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<thread id>.jsonl.

use mau_core::proto::{FormOption, FormQuestion, Limit, PlanStep, QuestionForm, Role, ToolState};
use serde_json::Value;

use super::{P, TailMeta, between, clip_output, first_line, hc_messages, pretty, step_state, ts};

/// A Codex user turn. Codex injects context (`<environment_context>`, `<user_instructions>`,
/// subagent reports…) as user turns wrapped in snake_case tags; answers to the agent's
/// questions arrive as `<send_user_message_question_reply>` JSON.
fn codex_user(t: &str, at: i64) -> Vec<P> {
    let t = t.trim();
    if let Some(json) = between(t, "<send_user_message_question_reply>", "</send_user_message_question_reply>") {
        let answers: Vec<String> = serde_json::from_str::<Vec<Value>>(json)
            .unwrap_or_default()
            .iter()
            .filter_map(|a| a.get("answer").and_then(Value::as_str).map(String::from))
            .collect();
        return if answers.is_empty() { vec![] } else { vec![P::new(Role::User, answers.join("\n"), None, at)] };
    }
    if let Some(items) = hc_messages(t, at) {
        return items;
    }
    let injected = t.starts_with('<') && t.find('>').is_some_and(|i| t[1..i].contains('_') && !t[1..i].contains(' '));
    if t.is_empty() || injected { vec![] } else { vec![P::new(Role::User, t.to_string(), None, at)] }
}

fn codex_patch(item: &Value, at: i64) -> P {
    let mut full = Vec::new();
    let mut files = Vec::new();
    let mut diffs = Vec::new();
    if let Some(changes) = item.get("changes").and_then(Value::as_object) {
        for (path, change) in changes {
            full.push(path.clone());
            files.push(path.rsplit('/').next().unwrap_or(path).to_string());
            if let Some(d) = change.get("unified_diff").and_then(Value::as_str) {
                diffs.push(d.lines().take(80).collect::<Vec<_>>().join("\n"));
            } else if let Some(c) = change.get("content").and_then(Value::as_str) {
                // A new file (or one deleted) comes whole, not as a diff: its lines as added.
                let sign = if change.get("type").and_then(Value::as_str) == Some("delete") { "-" } else { "+" };
                diffs.push(c.lines().take(80).map(|l| format!("{sign}{l}")).collect::<Vec<_>>().join("\n"));
            }
        }
    }
    let text = if files.is_empty() { "Edit files".to_string() } else { format!("Edit {}", files.join(", ")) };
    let detail = if diffs.is_empty() { pretty(item) } else { diffs.join("\n") };
    let failed = item.get("status").and_then(Value::as_str) == Some("failed");
    let mut p = P::tool(text, Some(detail), at, "Edit", None, if failed { ToolState::Failed } else { ToolState::Done }, None);
    p.tool.as_mut().unwrap().files = full;
    p
}

pub(super) fn items(v: &Value) -> Vec<P> {
    let at = ts(v);
    let payload = v.get("payload").unwrap_or(&Value::Null);
    let ptype = payload.get("type").and_then(Value::as_str).unwrap_or_default();
    let text_of = |content: Option<&Value>| -> String {
        content
            .and_then(Value::as_array)
            .map(|parts| parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    match (v.get("type").and_then(Value::as_str), ptype) {
        (Some("event_msg"), "item_completed") => {
            let item = payload.get("item").unwrap_or(&Value::Null);
            match item.get("type").and_then(Value::as_str).unwrap_or_default() {
                "UserMessage" => codex_user(&text_of(item.get("content")), at),
                "AgentMessage" => {
                    let t = text_of(item.get("content"));
                    if t.is_empty() { vec![] } else { vec![P::new(Role::Assistant, t, None, at)] }
                }
                "CommandExecution" => {
                    let cmd = item
                        .pointer("/parsed_cmd/0/cmd")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| {
                            item.get("command").and_then(Value::as_array).and_then(|a| a.last()).and_then(Value::as_str).map(String::from)
                        })
                        .unwrap_or_default();
                    let output = item.get("aggregated_output").and_then(Value::as_str).map(clip_output);
                    let failed = item.get("exit_code").and_then(Value::as_i64).is_some_and(|c| c != 0)
                        || item.get("status").and_then(Value::as_str) == Some("failed");
                    let state = if failed { ToolState::Failed } else { ToolState::Done };
                    vec![P::tool(format!("$ {}", first_line(&cmd, 120)), Some(cmd), at, "exec", None, state, output)]
                }
                "FileChange" | "PatchApply" => {
                    vec![codex_patch(item, at)]
                }
                "Extension" => {
                    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("tool");
                    let q = item.get("query").and_then(Value::as_str).unwrap_or_default();
                    vec![P::tool(format!("{kind} {}", first_line(q, 80)), None, at, kind, None, ToolState::Done, None)]
                }
                // A subagent started: its own rollout is named by its thread.
                "SubAgentActivity" if item.get("kind").and_then(Value::as_str) == Some("started") => {
                    let path = item.get("agent_path").and_then(Value::as_str).unwrap_or_default();
                    let name = path.rsplit('/').next().unwrap_or(path);
                    let mut call = P::tool(format!("Agent: {name}"), None, at, "Agent", None, ToolState::Done, None);
                    call.tool.as_mut().unwrap().agent = item.get("agent_thread_id").and_then(Value::as_str).map(String::from);
                    vec![call]
                }
                "McpToolCall" => {
                    let tool = item.get("tool").and_then(Value::as_str).unwrap_or("mcp");
                    let failed = item.get("status").and_then(Value::as_str) == Some("failed");
                    let state = if failed { ToolState::Failed } else { ToolState::Done };
                    vec![P::tool(tool.to_string(), Some(pretty(item)), at, tool, None, state, None)]
                }
                _ => vec![],
            }
        }
        // Older rollouts: plain user/agent message events.
        (Some("event_msg"), "user_message") => {
            codex_user(payload.get("message").and_then(Value::as_str).unwrap_or_default(), at)
        }
        (Some("event_msg"), "agent_message") => {
            let t = payload.get("message").and_then(Value::as_str).unwrap_or_default().trim().to_string();
            if t.is_empty() { vec![] } else { vec![P::new(Role::Assistant, t, None, at)] }
        }
        (Some("event_msg"), "context_compacted") => vec![P::new(Role::Note, "Context compacted".into(), None, at)],
        _ => vec![],
    }
}

impl TailMeta {
    pub(super) fn codex(&mut self, v: &Value) {
        let payload = v.get("payload").unwrap_or(&Value::Null);
        let ptype = payload.get("type").and_then(Value::as_str).unwrap_or_default();
        match (v.get("type").and_then(Value::as_str), ptype) {
            (Some("turn_context"), _) => {
                if let Some(m) = payload.get("model").and_then(Value::as_str) {
                    self.model = Some(m.to_string());
                }
            }
            (Some("event_msg"), "task_started") => self.working = Some(true),
            (Some("event_msg"), "task_complete" | "turn_aborted") => {
                self.working = Some(false);
                self.ended_ms = self.ended_ms.max(ts(v));
            }
            (Some("event_msg"), "token_count") => {
                if let Some(info) = payload.get("info").filter(|i| !i.is_null()) {
                    if let Some(t) = info.pointer("/last_token_usage/total_tokens").and_then(Value::as_u64) {
                        self.context = Some(t);
                    }
                    if let Some(w) = info.get("model_context_window").and_then(Value::as_u64) {
                        self.window = Some(w);
                    }
                }
                if let Some(r) = payload.get("rate_limits").filter(|r| !r.is_null()) {
                    self.limits = ["primary", "secondary"]
                        .iter()
                        .filter_map(|k| r.get(*k).filter(|x| !x.is_null()))
                        .filter_map(|x| {
                            let used = x.get("used_percent").and_then(Value::as_f64)?;
                            let mins = x.get("window_minutes").and_then(Value::as_u64).unwrap_or(0);
                            let label = match mins {
                                0 => String::new(),
                                m if m % 1440 == 0 => format!("{}d", m / 1440),
                                m if m % 60 == 0 => format!("{}h", m / 60),
                                m => format!("{m}m"),
                            };
                            let resets = x.get("resets_at").and_then(Value::as_i64).unwrap_or(0) * 1000;
                            Some(Limit { label, used_pct: used, resets_ms: resets })
                        })
                        .collect();
                }
            }
            // A question Codex asks without stopping (request_user_input_async, all it has in
            // Default mode): it waits for the answer as a message. Your next message closes it.
            (Some("event_msg"), "item_completed") => {
                let item = payload.get("item").unwrap_or(&Value::Null);
                match item.get("type").and_then(Value::as_str) {
                    Some("AgentMessage") => {
                        if let Some(form) = item.get("questions").and_then(async_form) {
                            let id = item.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                            self.ask = Some((id, form));
                        }
                    }
                    Some("UserMessage") => self.ask = None,
                    _ => {}
                }
            }
            (Some("response_item"), "function_call") if payload.get("name").and_then(Value::as_str) == Some("update_plan") => {
                let args: Value = payload.get("arguments").and_then(Value::as_str).and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
                self.plan = args
                    .get("plan")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(i, st)| {
                        let text = st.get("step").and_then(Value::as_str).unwrap_or_default().to_string();
                        ((i + 1).to_string(), PlanStep { text, state: step_state(st.get("status").and_then(Value::as_str).unwrap_or_default()) })
                    })
                    .collect();
            }
            _ => {}
        }
    }
}

/// Codex's async questions as a form: `[{"title", "options": ["Tea", …]}]` (or the
/// `question`/`header` and `{label, description}` options of its blocking tool).
fn async_form(questions: &Value) -> Option<QuestionForm> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let questions: Vec<FormQuestion> = questions
        .as_array()?
        .iter()
        .map(|q| {
            let question = [s(q, "title"), s(q, "question")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| match o.as_str() {
                    Some(label) => FormOption { label: label.to_string(), description: String::new() },
                    None => FormOption { label: s(o, "label"), description: s(o, "description") },
                })
                .collect();
            FormQuestion { question, header: s(q, "header"), multi: q.get("multiple").and_then(Value::as_bool).unwrap_or(false), options }
        })
        .filter(|q| !q.question.is_empty())
        .collect();
    (!questions.is_empty()).then_some(QuestionForm { questions, request_id: None })
}

/// Your answers to Codex's questions, as the message it waits for.
pub fn async_reply(form: &QuestionForm, answers: &[String]) -> String {
    let list: Vec<Value> = form
        .questions
        .iter()
        .zip(answers)
        .map(|(q, a)| serde_json::json!({"question": q.question, "answer": a}))
        .collect();
    format!("<send_user_message_question_reply>{}</send_user_message_question_reply>", Value::Array(list))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Kind;
    use mau_core::proto::StepState;
    use serde_json::json;

    #[test]
    fn codex_items_parse() {
        let v: Value = serde_json::from_str(r#"{"timestamp":"2026-11-05T09:15:10.499Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Done."}]}}}"#).unwrap();
        assert_eq!(items(&v)[0].text, "Done.");
        let v: Value = serde_json::from_str(r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","command":["/bin/zsh","-lc","cat x"],"parsed_cmd":[{"cmd":"cat x"}]}}}"#).unwrap();
        assert_eq!(items(&v)[0].text, "$ cat x");
    }

    #[test]
    fn codex_new_file_reads_as_added_lines() {
        let item = json!({"type":"FileChange","changes":{"/x/notes.md":{"type":"add","content":"one\ntwo\n"}},"status":"completed"});
        let p = codex_patch(&item, 0);
        assert_eq!(p.text, "Edit notes.md");
        assert_eq!(p.detail.as_deref(), Some("+one\n+two"));
    }

    #[test]
    fn codex_async_question() {
        let mut m = TailMeta::default();
        m.read(Kind::Codex, &json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"m1",
            "delivery":"async","questions":[{"title":"Tea or coffee?","options":["Tea","Coffee"]}]}}}));
        let f = &m.ask.as_ref().unwrap().1;
        assert_eq!(f.questions[0].question, "Tea or coffee?");
        assert_eq!(f.questions[0].options[1].label, "Coffee");
        let reply = async_reply(f, &["Coffee".into()]);
        assert_eq!(codex_user(&reply, 0)[0].text, "Coffee");
        m.read(Kind::Codex, &json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[]}}}));
        assert!(m.ask.is_none());
    }

    #[test]
    fn codex_injected_turns() {
        assert!(codex_user("<environment_context>\n<cwd>/x</cwd>\n</environment_context>", 0).is_empty());
        assert_eq!(codex_user("<b>bold</b> please", 0)[0].text, "<b>bold</b> please");
        let a = codex_user("<send_user_message_question_reply>\n[{\"answer\":\"Убрать\",\"question\":\"q\"}]\n</send_user_message_question_reply>", 0);
        assert_eq!(a[0].text, "Убрать");
        let hc = codex_user(r#"<hc from="t77">DONE: ok</hc>"#, 0);
        assert_eq!((hc[0].role, hc[0].from.as_deref(), hc[0].text.as_str()), (Role::User, Some("t77"), "DONE: ok"));
    }

    #[test]
    fn codex_meta() {
        let mut m = TailMeta::default();
        m.read(Kind::Codex, &json!({"type":"turn_context","payload":{"model":"gpt-6-astra"}}));
        m.read(Kind::Codex, &json!({"type":"event_msg","payload":{"type":"token_count",
            "info":{"last_token_usage":{"total_tokens":129200},"model_context_window":258400},
            "rate_limits":{"primary":{"used_percent":10.0,"window_minutes":10080,"resets_at":1794387649},"secondary":{"used_percent":40.0,"window_minutes":300,"resets_at":1}}}}));
        m.read(Kind::Codex, &json!({"type":"response_item","payload":{"type":"function_call","name":"update_plan",
            "arguments":"{\"plan\":[{\"step\":\"A\",\"status\":\"completed\"},{\"step\":\"B\",\"status\":\"in_progress\"}]}"}}));
        let meta = crate::meta::meta(Kind::Codex, "x", &m);
        assert_eq!(meta.model.as_deref(), Some("gpt-6-astra"));
        assert_eq!(meta.context_pct, Some(50.0));
        assert_eq!(meta.limits.iter().map(|l| (l.label.as_str(), l.used_pct)).collect::<Vec<_>>(), [("7d", 10.0), ("5h", 40.0)]);
        assert_eq!(meta.limits[0].resets_ms, 1794387649000);
        assert_eq!(meta.plan.iter().map(|s| (s.text.as_str(), s.state)).collect::<Vec<_>>(), [("A", StepState::Done), ("B", StepState::Active)]);
    }

    #[test]
    fn a_turn_that_ends_says_when() {
        let mut meta = TailMeta::default();
        for line in [
            r#"{"timestamp":"2026-11-05T09:15:10.000Z","type":"event_msg","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-11-05T09:15:20.000Z","type":"event_msg","payload":{"type":"turn_aborted"}}"#,
        ] {
            meta.codex(&serde_json::from_str(line).unwrap());
        }
        assert_eq!(meta.working, Some(false));
        assert_eq!(meta.ended_ms, 1_793_870_120_000);
    }
}
