//! Oh My Pi's (`omp`) sessions: ~/.omp/agent/sessions/<folder slug>/<time>_<id>.jsonl.

use mau_core::proto::{Role, ToolState};
use serde_json::Value;

use super::{P, TailMeta, clip_output, edited_file, first_line, form_of, push_user, tool_detail, tool_summary, ts};

/// Oh My Pi's tools under Claude's names, so steps get the same icons and diffs.
fn omp_tool(name: &str, args: &Value) -> (String, Value) {
    let mapped = match name {
        "bash" => "Bash",
        "read" => "Read",
        "write" => "Write",
        "edit" => "Edit",
        "grep" => "Grep",
        "glob" | "find" => "Glob",
        other => other,
    };
    let mut input = args.clone();
    if let (Some(o), Some(p)) = (input.as_object_mut(), args.get("path").cloned()) {
        o.entry("file_path").or_insert(p);
        o.remove("i");
    }
    (mapped.to_string(), input)
}

pub(super) fn items(v: &Value) -> Vec<P> {
    if v.get("type").and_then(Value::as_str) != Some("message") {
        return vec![];
    }
    let at = ts(v);
    let Some(m) = v.get("message") else { return vec![] };
    let parts = m.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
    let texts = || parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    match m.get("role").and_then(Value::as_str) {
        Some("user") => push_user(&mut out, &texts(), true, at),
        Some("assistant") => {
            for p in &parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let t = p.get("text").and_then(Value::as_str).unwrap_or_default().trim();
                        if !t.is_empty() {
                            out.push(P::new(Role::Assistant, t.to_string(), None, at));
                        }
                    }
                    Some("toolCall") => {
                        let raw = p.get("name").and_then(Value::as_str).unwrap_or("tool");
                        let args = p.get("arguments").cloned().unwrap_or(Value::Null);
                        let (name, input) = omp_tool(raw, &args);
                        // omp states each call's intent in plain words: it reads better.
                        let intent = p.get("intent").or_else(|| args.get("i")).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
                        let text = intent.map(|i| first_line(i, 120)).unwrap_or_else(|| tool_summary(&name, &input));
                        let key = p.get("id").and_then(Value::as_str).map(String::from);
                        let mut call = P::tool(text, Some(tool_detail(&name, &input)), at, &name, key, ToolState::Running, None);
                        call.tool.as_mut().unwrap().files = edited_file(&name, &input).into_iter().collect();
                        out.push(call);
                    }
                    _ => {}
                }
            }
        }
        Some("toolResult") => {
            if let Some(key) = m.get("toolCallId").and_then(Value::as_str) {
                let failed = m.get("isError").and_then(Value::as_bool).unwrap_or(false);
                out.push(P::result(key.into(), failed, clip_output(&texts()), at));
            }
        }
        _ => {}
    }
    out
}

impl TailMeta {
    pub(super) fn omp(&mut self, v: &Value) {
        let Some(m) = v.get("message") else { return };
        // omp's `ask` waits on its own list until answered; its result closes it.
        if m.get("role").and_then(Value::as_str) == Some("toolResult") {
            if let (Some((id, _)), Some(done)) = (&self.ask, m.get("toolCallId").and_then(Value::as_str))
                && id == done
            {
                self.ask = None;
            }
            return;
        }
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            return;
        }
        for p in m.get("content").and_then(Value::as_array).into_iter().flatten() {
            if p.get("type").and_then(Value::as_str) == Some("toolCall") && p.get("name").and_then(Value::as_str) == Some("ask") {
                let args = p.get("arguments").cloned().unwrap_or(Value::Null);
                if let Some(mut form) = form_of(&args) {
                    for (q, raw) in form.questions.iter_mut().zip(args.get("questions").and_then(Value::as_array).into_iter().flatten()) {
                        q.multi = q.multi || raw.get("multi").and_then(Value::as_bool).unwrap_or(false);
                    }
                    let id = p.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                    self.ask = Some((id, form));
                }
            }
        }
        if let Some(model) = m.get("model").and_then(Value::as_str) {
            self.model = Some(model.rsplit('/').next().unwrap_or(model).to_string());
        }
        if let Some(t) = m.pointer("/contextSnapshot/promptTokens").and_then(Value::as_u64) {
            self.context = Some(t);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Kind;
    use serde_json::json;

    #[test]
    fn omp_items_parse() {
        let call = json!({"type":"message","timestamp":"2026-11-04T09:28:37.494Z","message":{"role":"assistant","model":"deepseek/deepseek-v4.1-flash",
            "contextSnapshot":{"promptTokens":24069},
            "content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Checking."},
            {"type":"toolCall","id":"t1","name":"bash","arguments":{"i":"Listing files","command":"ls -la"},"intent":"Listing files"}]}});
        let parsed = items(&call);
        assert_eq!(parsed.len(), 2);
        assert_eq!((parsed[0].role, parsed[0].text.as_str()), (Role::Assistant, "Checking."));
        assert_eq!(parsed[1].text, "Listing files");
        assert_eq!(parsed[1].detail.as_deref(), Some("ls -la"));
        assert_eq!(parsed[1].tool.as_ref().unwrap().name, "Bash");
        let res = items(&json!({"type":"message","timestamp":"2026-11-04T09:28:38.000Z","message":{"role":"toolResult","toolCallId":"t1","isError":true,"content":[{"type":"text","text":"boom"}]}}));
        assert_eq!(res[0].result, Some((true, "boom".to_string())));
        let user = items(&json!({"type":"message","timestamp":"2026-11-04T09:28:11.305Z","message":{"role":"user","content":[{"type":"text","text":"Привет"}]}}));
        assert_eq!((user[0].role, user[0].text.as_str()), (Role::User, "Привет"));
        let mut m = TailMeta::default();
        m.read(Kind::Omp, &call);
        assert_eq!((m.model.as_deref(), m.context), (Some("deepseek-v4.1-flash"), Some(24069)));
    }

    #[test]
    fn omp_ask_is_a_form_until_answered() {
        let mut m = TailMeta::default();
        m.read(Kind::Omp, &json!({"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":"a1","name":"ask","arguments":
            {"questions":[{"id":"drink","question":"Tea or coffee?","options":[{"label":"Tea","description":"leaves"},{"label":"Coffee","description":"beans"}]}]}}]}}));
        let f = &m.ask.as_ref().unwrap().1;
        assert_eq!((f.questions[0].question.as_str(), f.questions[0].options[1].label.as_str()), ("Tea or coffee?", "Coffee"));
        m.read(Kind::Omp, &json!({"type":"message","message":{"role":"toolResult","toolCallId":"a1","content":[{"type":"text","text":"Coffee"}]}}));
        assert!(m.ask.is_none());
    }
}
