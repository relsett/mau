//! Antigravity's ask_question picker. The transcript identifies the request, the
//! terminal tells us where the cursor actually is. Neither is sufficient alone.

use std::{collections::HashSet, sync::LazyLock, time::Duration};

use anyhow::{Result, ensure};
use mau_core::proto::{FormAnswer, Line, QuestionForm, Status};

use crate::{
    screen,
    sessions::{Registry, Session},
    transcript::Kind,
};

const CHANGED: &str = "The question has changed";
const CHECK: &str = "Check on your computer.";

fn footer(s: &str) -> bool {
    (s.contains("Navigate") && s.contains("enter ") && s.ends_with("esc Skip"))
        || s.ends_with("enter Submit · esc Back")
}

pub fn asking(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .map(Line::text)
        .filter(|s| !s.trim().is_empty())
        .take(2)
        .any(|s| footer(s.trim()))
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Page {
    index: usize,
    cursor: usize,
    checked: Vec<usize>,
    writing: Option<String>,
}

/// Require the entire visible question and every numbered row. A clipped picker,
/// a command menu or a permission dialog must never receive our Enter.
fn page(lines: &[Line], form: &QuestionForm) -> Option<Page> {
    let rows: Vec<_> = lines
        .iter()
        .map(Line::text)
        .filter(|s| !s.trim().is_empty())
        .collect();
    let end = rows.iter().rposition(|s| footer(s.trim()))?;
    if rows.len() - end > 2 {
        return None;
    }
    let start = rows[..end]
        .iter()
        .rposition(|s| s.trim().starts_with("Question "))?;
    let header = rows[start].trim().strip_prefix("Question ")?;
    let (number, title) = header.split_once(": ")?;
    let (i, n) = number.split_once('/')?;
    let index = i.parse::<usize>().ok()?.checked_sub(1)?;
    if n.parse::<usize>().ok()? != form.questions.len() {
        return None;
    }
    let q = form.questions.get(index)?;
    let mut at = start + 1;
    let mut cursor = None;
    let mut checked = Vec::new();
    let fits = |s: &str, want: &str, at: &mut usize| {
        let compact = |t: &str| t.split_whitespace().collect::<String>();
        let mut got = compact(s);
        let want = compact(want);
        while got.len() < want.len() && *at < end && want.starts_with(&got) {
            got += &compact(&rows[*at]);
            *at += 1;
        }
        got == want
    };
    if !fits(title, &q.question, &mut at) {
        return None;
    }
    for (j, label) in q
        .options
        .iter()
        .map(|o| o.label.as_str())
        .chain(["Write-in..."])
        .enumerate()
    {
        let mut row = rows.get(at)?.trim();
        at += 1;
        if let Some(selected) = row.strip_prefix("> ") {
            if cursor.replace(j).is_some() {
                return None;
            }
            row = selected;
        }
        let mut text = row.strip_prefix(&format!("{}. ", j + 1))?;
        if q.multi && j < q.options.len() {
            if let Some(marked) = text.strip_prefix("[x] ") {
                checked.push(j);
                text = marked;
            } else {
                text = text.strip_prefix("[ ] ")?;
            }
        }
        if !fits(text, label, &mut at) {
            return None;
        }
    }
    let cursor = cursor?;
    let writing = if rows[end].trim().ends_with("esc Back") {
        if cursor != q.options.len() || at >= end || rows[at].trim() != "Your answer:" {
            return None;
        }
        Some(
            rows[at + 1..end]
                .iter()
                .map(|s| s.trim())
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        if at != end {
            return None;
        }
        None
    };
    Some(Page {
        index,
        cursor,
        checked,
        writing,
    })
}

pub fn ready(lines: &[Line], form: &QuestionForm) -> bool {
    page(lines, form).is_some_and(|p| p.index == 0 && p.writing.is_none() && p.checked.is_empty())
}

struct Picker<'a> {
    reg: &'a Registry,
    session: &'a Session,
    form: &'a QuestionForm,
}

impl Picker<'_> {
    async fn read(&self) -> Result<Option<Page>> {
        let s = self.session;
        let (path, Kind::Agy) = s
            .transcript
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!(CHANGED))?
        else {
            anyhow::bail!(CHANGED)
        };
        ensure!(
            self.reg.get(&s.info.id).is_some_and(
                |now| now.transcript == s.transcript && now.info.instance == s.info.instance
            ),
            CHANGED
        );
        let lines = screen::parse(&self.reg.backends.screen(s, 80).await?);
        let current = self
            .reg
            .transcripts
            .read(path, Kind::Agy, false, |t| t.ask().cloned())
            .await;
        ensure!(current.as_ref() == Some(self.form), CHANGED);
        Ok(page(&lines, self.form))
    }

    /// Wait for the redraw, never repeat a key on a slow pane.
    async fn expect(&self, expected: &Page) -> Result<()> {
        for _ in 0..15 {
            if self.read().await?.as_ref() == Some(expected) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        anyhow::bail!(CHECK)
    }

    async fn key(&self, expected: &Page, key: &str) -> Result<()> {
        self.expect(expected).await?;
        self.reg.backends.key(self.session, key).await
    }

    async fn walk(&self, p: &mut Page, to: usize) -> Result<()> {
        while p.cursor != to {
            let down = p.cursor < to;
            self.key(p, if down { "Down" } else { "Up" }).await?;
            if down { p.cursor += 1 } else { p.cursor -= 1 }
        }
        Ok(())
    }

    async fn fill(&self, answers: &[FormAnswer]) -> Result<()> {
        for (index, (q, a)) in self.form.questions.iter().zip(answers).enumerate() {
            let mut p = Page {
                index,
                ..Page::default()
            };
            // The first page may already have its cursor on a different row.
            if index == 0 {
                p.cursor = self
                    .read()
                    .await?
                    .ok_or_else(|| anyhow::anyhow!(CHECK))?
                    .cursor
            }
            if let Some(text) = a.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                self.walk(&mut p, q.options.len()).await?;
                self.key(&p, "Enter").await?;
                p.writing = Some(String::new());
                self.expect(&p).await?;
                self.reg
                    .backends
                    .send_text(self.session, text, false)
                    .await?;
                p.writing = Some(text.into());
            } else {
                for &pick in &a.picks {
                    let row = pick as usize - 1;
                    self.walk(&mut p, row).await?;
                    if q.multi {
                        self.key(&p, " ").await?;
                        p.checked.push(row);
                        p.checked.sort_unstable();
                    }
                }
            }
            // On the last page this submits immediately. There is no review tab.
            self.key(&p, "Enter").await?;
        }
        Ok(())
    }
}

static BUSY: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub fn answering(id: &str) -> bool {
    BUSY.lock().unwrap().contains(id)
}

pub async fn answer(
    reg: &Registry,
    session: &Session,
    form: &QuestionForm,
    answers: &[FormAnswer],
) -> Result<()> {
    ensure!(
        form.request_id.is_some() && session.info.status == Status::Blocked,
        CHANGED
    );
    for a in answers {
        ensure!(
            a.picks.iter().collect::<HashSet<_>>().len() == a.picks.len(),
            "An option was picked twice"
        );
        if let Some(text) = a.text.as_deref().filter(|s| !s.trim().is_empty()) {
            ensure!(
                a.picks.is_empty() && !text.chars().any(char::is_control),
                CHECK
            );
        }
    }
    // A second phone must not run a second sequence of keystrokes in this pane.
    struct Guard(String);
    impl Drop for Guard {
        fn drop(&mut self) {
            BUSY.lock().unwrap().remove(&self.0);
        }
    }
    ensure!(
        BUSY.lock().unwrap().insert(session.info.id.clone()),
        "An answer is already being sent."
    );
    let _guard = Guard(session.info.id.clone());
    Picker { reg, session, form }.fill(answers).await?;
    // The last Enter can be lost. Do not let a checked box, another page or the
    // write-in field look like success just because it is no longer the first page.
    let (path, kind) = session
        .transcript
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let pending = reg
            .transcripts
            .read(path, *kind, false, |t| t.ask().cloned())
            .await;
        if pending.as_ref() != Some(form) {
            return Ok(());
        }
    }
    anyhow::bail!(CHECK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mau_core::proto::{FormOption, FormQuestion};

    fn form() -> QuestionForm {
        QuestionForm {
            request_id: Some("example".into()),
            questions: vec![FormQuestion {
                question: "Pick colors?".into(),
                header: String::new(),
                multi: true,
                options: ["Red", "Blue"]
                    .map(|s| FormOption {
                        label: s.into(),
                        description: String::new(),
                    })
                    .to_vec(),
            }],
        }
    }

    const PICK: &str = "Question 1/1: Pick colors?\n> 1. [ ] Red\n  2. [ ] Blue\n  3. Write-in...\n  ↑/↓ Navigate · space Toggle · enter Submit · esc Skip\nesc to cancel   auto";

    #[test]
    fn only_a_matching_picker_is_actionable() {
        let f = form();
        let lines = screen::parse(PICK);
        assert!(ready(&lines, &f));
        assert_eq!(
            screen::read_agent(&lines, "", "agy").status,
            Status::Blocked
        );
        assert!(ready(
            &screen::parse(&PICK.replace("Pick colors?", "Pick\n colors?")),
            &f
        ));
        for other in [
            PICK.replace("Blue", "Green"),
            PICK.replace("1/1", "1/2"),
            PICK.replace("> ", ""),
            PICK.replace("colors", "fruits"),
            PICK.replace("esc Skip", "esc Cancel"),
            format!("{PICK}\n>\nidle"),
        ] {
            assert!(!ready(&screen::parse(&other), &f));
        }
        let marked = screen::parse(&PICK.replace("[ ] Red", "[x] Red"));
        assert_eq!(page(&marked, &f).unwrap().checked, [0]);
        assert!(!ready(&marked, &f));
    }

    #[test]
    fn writing_is_not_an_empty_picker() {
        let writing = "Question 1/1: Pick colors?\n  1. [ ] Red\n  2. [ ] Blue\n> 3. Write-in...\n  Your answer:\n  Pale green\n  enter Submit · esc Back\nesc to cancel";
        let lines = screen::parse(writing);
        assert!(asking(&lines));
        assert!(!ready(&lines, &form()));
        assert_eq!(
            page(&lines, &form()).unwrap().writing.as_deref(),
            Some("Pale green")
        );
    }
}
