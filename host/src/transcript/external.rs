//! External chat daemons: simple append-only JSONL lines
//! `{"role":"user"|"assistant"|"system","content":"...","timestamp":"2026-12-15T19:00:00Z"}`.

use mau_core::proto::Role;
use serde_json::Value;

use super::{P, ts};

pub(super) fn items(v: &Value) -> Vec<P> {
    let text = v
        .get("content")
        .or_else(|| v.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if text.is_empty() {
        return vec![];
    }
    let at = ts(v);
    let role = match v.get("role").and_then(Value::as_str) {
        Some("user") => Role::User,
        Some("assistant") => Role::Assistant,
        Some("system") | Some("note") => Role::Note,
        _ => return vec![],
    };
    vec![P::new(role, text.to_string(), None, at)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_external_jsonl_roles_and_timestamps() {
        let u = items(&json!({"role":"user","content":"Привет","timestamp":"2026-12-15T19:00:00+00:00"}));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].role, Role::User);
        assert_eq!(u[0].text, "Привет");
        assert!(u[0].at > 0);

        let a = items(&json!({"role":"assistant","content":"На месте","timestamp":"2026-12-15T19:00:05Z"}));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].role, Role::Assistant);
        assert_eq!(a[0].at - u[0].at, 5000);

        assert!(items(&json!({"role":"assistant","content":"   "})).is_empty());
    }
}
