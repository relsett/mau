//! Antigravity CLI's transcript_full.jsonl. Each planner step may call several tools.
//! Their results have no call ids: they occupy the next step indices, in call order.

use mau_core::proto::{FormOption, FormQuestion, PlanStep, QuestionForm, Role, ToolState};
use serde_json::{Value, json};

use super::{P, TailMeta, between, chrono_like_ms, clip_output, edited_file, hc_messages, step_state, tool_detail, tool_summary};

/// Use the same names and fields as the other agents for tool cards and file changes.
fn tool<'a>(name: &'a str, args: &Value) -> (&'a str, Value) {
    let edit = |e: &Value| json!({"old_string":e["Target"], "new_string":e["Replacement"]});
    match name {
        "run_command" => ("Bash", json!({"command":args["CommandLine"], "description":args["toolSummary"]})),
        "read_file" => ("Read", json!({"file_path":args["Path"]})),
        "write_file" => ("Write", json!({"file_path":args["Path"], "content":args["Content"]})),
        "edit_file" => {
            if let Some(edits) = args["Edits"].as_array() {
                ("MultiEdit", json!({"file_path":args["Path"], "edits":edits.iter().map(edit).collect::<Vec<_>>()}))
            } else {
                let mut input = edit(args);
                input["file_path"] = args["Path"].clone();
                ("Edit", input)
            }
        }
        "search_web" => ("WebSearch", args.clone()),
        _ => (name, args.clone()),
    }
}

pub(super) fn items(v: &Value) -> Vec<P> {
    let at = v["created_at"].as_str().and_then(chrono_like_ms).unwrap_or_default();
    let content = v["content"].as_str().unwrap_or_default().trim();
    let mut out = Vec::new();
    match v["type"].as_str() {
        Some("USER_INPUT") if v["source"] == "USER_EXPLICIT" => {
            // The same field includes the CLI's metadata and settings after the request.
            if let Some(text) = between(content, "<USER_REQUEST>", "</USER_REQUEST>").filter(|s| !s.is_empty()) {
                if let Some(items) = hc_messages(text, at) {
                    out.extend(items);
                } else {
                    out.push(P::new(Role::User, text.into(), None, at));
                }
            }
        }
        Some("PLANNER_RESPONSE") => {
            if !content.is_empty() {
                out.push(P::new(Role::Assistant, content.into(), None, at));
            }
            if let (Some(step), Some(calls)) = (v["step_index"].as_u64(), v["tool_calls"].as_array()) {
                for (i, call) in calls.iter().enumerate() {
                    let Some(raw) = call["name"].as_str() else { continue };
                    if raw == "update_steps" {
                        continue; // Already shown in the plan.
                    }
                    let Some(key) = step.checked_add(1 + i as u64) else { continue };
                    let (name, input) = tool(raw, &call["args"]);
                    let mut row =
                        P::tool(tool_summary(name, &input), Some(tool_detail(name, &input)), at, name, Some(key.to_string()), ToolState::Running, None);
                    row.tool.as_mut().unwrap().files = edited_file(name, &input).into_iter().collect();
                    out.push(row);
                }
            }
        }
        Some("GENERIC") => {
            if let Some(step) = v["step_index"].as_u64() {
                // A background command returns once with RUNNING and its task handle.
                // The call that launched it is over, even if the command is still going.
                let failed = v["status"] == "ERROR" || v["exit_code"].as_i64().is_some_and(|code| code != 0);
                let output = if content.is_empty() { v["error"].as_str().unwrap_or_default() } else { content };
                out.push(P::result(step.to_string(), failed, clip_output(output), at));
            }
        }
        Some("ERROR_MESSAGE") if !content.is_empty() => out.push(P::new(Role::Note, content.into(), None, at)),
        _ => {}
    }
    out
}

/// agy assigns the tool's result the next step number, even for a skipped question.
/// Never discard an invalid option: it would shift every subsequent answer.
fn question_form(call: &Value) -> Option<QuestionForm> {
    let label = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let questions = call.pointer("/args/questions")?.as_array()?.iter().map(|q| {
        let options = q["options"].as_array()?.iter().map(|o| {
            Some(FormOption { label: label(o)?, description: String::new() })
        }).collect::<Option<Vec<_>>>()?;
        Some(FormQuestion {
            question: label(&q["question"])?,
            header: String::new(),
            multi: q.get("is_multi_select").map_or(Some(false), Value::as_bool)?,
            options,
        })
    }).collect::<Option<Vec<_>>>()?;
    if questions.is_empty() { return None }
    // A new call gets a fresh id even with identical words or after a pane is reused.
    let mut nonce = [0; 16];
    crate::getrandom(&mut nonce).ok()?;
    Some(QuestionForm { questions, request_id: Some(format!("{:032x}", u128::from_le_bytes(nonce))) })
}

impl TailMeta {
    pub(super) fn agy(&mut self, v: &Value) {
        match v["type"].as_str() {
            Some("GENERIC") => {
                if let Some(step) = v["step_index"].as_u64()
                    && self.ask.as_ref().is_some_and(|(key, _)| *key == step.to_string())
                {
                    self.ask = None;
                }
                return;
            }
            Some("USER_INPUT" | "ERROR_MESSAGE" | "PLANNER_RESPONSE") => self.ask = None,
            _ => return,
        }
        if v["type"] != "PLANNER_RESPONSE" { return }
        if let (Some(step), Some(calls)) = (v["step_index"].as_u64(), v["tool_calls"].as_array()) {
            let mut asks = calls.iter().enumerate().filter(|(_, c)| c["name"] == "ask_question");
            if let Some((i, call)) = asks.next()
                && asks.next().is_none()
                && let Some(key) = step.checked_add(1 + i as u64)
                && let Some(form) = question_form(call)
            {
                self.ask = Some((key.to_string(), form));
            }
        }
        if let Some(model) = v["model"].as_str() {
            self.model = Some(model.into());
        }
        if let Some(input) = v["input_tokens"].as_u64() {
            self.context = Some(input.saturating_add(v["cache_read_tokens"].as_u64().unwrap_or(0)).saturating_add(v["output_tokens"].as_u64().unwrap_or(0)));
        }
        for call in v["tool_calls"].as_array().into_iter().flatten() {
            if call["name"] == "update_steps"
                && let Some(steps) = call.pointer("/args/steps").and_then(Value::as_array)
            {
                self.plan = steps
                    .iter()
                    .enumerate()
                    .filter_map(|(i, step)| {
                        let text = step["title"].as_str()?.to_string();
                        let state = step_state(step["status"].as_str().unwrap_or_default());
                        Some(((i + 1).to_string(), PlanStep { text, state }))
                    })
                    .collect();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{Kind, Tail};
    use mau_core::proto::StepState;
    use std::io::Write;

    #[test]
    fn only_the_request_and_visible_reply() {
        let user = json!({"type":"USER_INPUT","source":"USER_EXPLICIT","created_at":"2026-11-05T09:15:09Z",
            "content":"<USER_REQUEST>\nHello\nworld\n</USER_REQUEST>\n<ADDITIONAL_METADATA>hidden</ADDITIONAL_METADATA>"});
        let rows = items(&user);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].role, rows[0].text.as_str(), rows[0].at), (Role::User, "Hello\nworld", 1793870109000));
        assert!(items(&json!({"type":"USER_INPUT","source":"USER_EXPLICIT","content":"<USER_REQUEST>unfinished"})).is_empty());
        assert!(items(&json!({"type":"SYSTEM_MESSAGE","content":"hidden"})).is_empty());
        assert!(items(&json!({"type":"PLANNER_RESPONSE","thinking":"hidden"})).is_empty());
        let reply = items(&json!({"type":"PLANNER_RESPONSE","content":"Answer","thinking":"hidden"}));
        assert_eq!(reply.len(), 1);
        assert_eq!((reply[0].role, reply[0].text.as_str()), (Role::Assistant, "Answer"));
        let peer = items(&json!({"type":"USER_INPUT","source":"USER_EXPLICIT","created_at":"2026-11-05T09:15:10Z",
            "content":"<USER_REQUEST>\n<hc from=\"t77\">DONE: ready</hc>\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>"}));
        assert_eq!((peer[0].role, peer[0].from.as_deref(), peer[0].text.as_str()), (Role::User, Some("t77"), "DONE: ready"));
    }

    #[test]
    fn questions_end_only_with_their_own_result_or_a_new_turn() {
        let mut m = TailMeta::default();
        let mut call = json!({"type":"PLANNER_RESPONSE","step_index":7,"status":"DONE","tool_calls":[
            {"name":"update_steps"}, {"name":"ask_question","args":{"questions":[
                {"question":"Fruit?", "options":["Apple","Pear"]},
                {"question":"Colors?", "is_multi_select":true, "options":["Red","Blue"]}
            ]}}]});
        m.agy(&call);
        let first = m.ask.clone().unwrap().1;
        assert!(first.request_id.is_some());
        assert_eq!(first.questions[0].options[1].label, "Pear");
        assert!(first.questions[1].multi);
        m.agy(&json!({"type":"GENERIC","step_index":8}));
        assert_eq!(m.ask.as_ref().unwrap().1, first);
        m.agy(&json!({"type":"GENERIC","step_index":9,"status":"DONE"}));
        assert!(m.ask.is_none());
        m.agy(&call);
        assert_ne!(m.ask.as_ref().unwrap().1.request_id, first.request_id);
        m.agy(&json!({"type":"USER_INPUT"}));
        assert!(m.ask.is_none());
        call["tool_calls"][1]["args"]["questions"][0]["options"][0] = json!(null);
        m.agy(&call);
        assert!(m.ask.is_none());
    }

    #[test]
    fn parallel_results_follow_their_planner_step() {
        let dir = std::env::temp_dir().join(format!("mau-agy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("transcript_full.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        let call = json!({"type":"PLANNER_RESPONSE","step_index":1,"model":"gemini","input_tokens":100,"cache_read_tokens":500,"output_tokens":30,
        "tool_calls":[
            {"name":"update_steps","args":{"steps":[{"title":"Test","status":"in_progress"}]}},
            {"name":"run_command","args":{"CommandLine":"cargo test","toolSummary":"Run tests"}},
            {"name":"edit_file","args":{"Path":"/project/file","Edits":[{"Target":"a","Replacement":"b"}]}}
        ]});
        writeln!(f, "{call}").unwrap();
        let mut tail = Tail::new(path, Kind::Agy, false);
        tail.advance();
        assert_eq!((tail.meta.model.as_deref(), tail.meta.context), (Some("gemini"), Some(630)));
        assert_eq!(tail.meta.plan[0].1.state, StepState::Active);
        let stamp = tail.stamp();
        let rows = tail.since(0, 0);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].text.as_str(), rows[0].detail.as_deref()), ("Run tests", Some("cargo test")));
        assert_eq!(rows[0].tool.as_ref().unwrap().state, ToolState::Running);
        assert_eq!(rows[1].detail.as_deref(), Some("- a\n+ b"));
        assert_eq!(rows[1].tool.as_ref().unwrap().files, ["/project/file"]);
        for result in [
            json!({"type":"GENERIC","step_index":2,"content":"plan"}),
            json!({"type":"GENERIC","step_index":3,"status":"DONE","exit_code":1,"content":"failed"}),
            json!({"type":"GENERIC","step_index":4,"status":"DONE","content":"edited"}),
        ] {
            writeln!(f, "{result}").unwrap();
        }
        tail.advance();
        let updated = tail.since(0, stamp);
        assert_eq!(updated.len(), 2);
        let first = updated[0].tool.as_ref().unwrap();
        assert_eq!((first.state, first.output.as_deref()), (ToolState::Failed, Some("failed")));
        assert_eq!(updated[1].tool.as_ref().unwrap().state, ToolState::Done);
        assert_eq!(tail.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
