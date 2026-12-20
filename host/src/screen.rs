//! Terminal text → styled lines for the phone, plus what we read off the screen:
//! whether the agent is working and which numbered choices a question offers.

use mau_core::proto::{Choice, Line, Span, Status, style};

/// Parses text with ANSI escapes (as `tmux capture-pane -e` or Herdr's `ansi` format give it)
/// into lines of styled spans. Only SGR is interpreted; other sequences are dropped.
pub fn parse(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut cur = Line::default();
    let mut pen = Pen::default();
    let mut buf = String::new();
    let mut chars = text.chars().peekable();
    let flush = |buf: &mut String, cur: &mut Line, pen: &Pen| {
        if buf.is_empty() {
            return;
        }
        let span = Span { text: std::mem::take(buf), fg: pen.fg, bg: pen.bg, style: pen.style };
        match cur.spans.last_mut() {
            Some(last) if last.fg == span.fg && last.bg == span.bg && last.style == span.style => {
                last.text.push_str(&span.text)
            }
            _ => cur.spans.push(span),
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                flush(&mut buf, &mut cur, &pen);
                trim_line(&mut cur);
                lines.push(std::mem::take(&mut cur));
            }
            '\r' => {}
            '\x1b' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    let mut params = String::new();
                    let mut fin = '\0';
                    for ch in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&ch) {
                            fin = ch;
                            break;
                        }
                        params.push(ch);
                    }
                    if fin == 'm' {
                        flush(&mut buf, &mut cur, &pen);
                        pen.sgr(&params);
                    }
                }
                Some(']') => {
                    // OSC: up to BEL or ESC \
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            c if (c as u32) < 0x20 && c != '\t' => {}
            c => buf.push(c),
        }
    }
    flush(&mut buf, &mut cur, &pen);
    if !cur.spans.is_empty() {
        trim_line(&mut cur);
        lines.push(cur);
    }
    // The screen below the last drawn line is padding.
    while lines.last().is_some_and(|l: &Line| l.spans.is_empty()) {
        lines.pop();
    }
    lines
}

/// Cuts off a side panel (Claude Code's diff panel and the like): a vertical rule '│' at the
/// same column on most recent lines. The phone wraps lines, so a right-hand column would
/// otherwise scatter through the text.
pub fn drop_side_panel(lines: &mut [Line]) {
    const MIN_COL: usize = 40;
    let recent = &lines[lines.len().saturating_sub(60)..];
    let mut counts: std::collections::HashMap<usize, usize> = Default::default();
    let mut long = 0;
    for l in recent {
        let chars: Vec<char> = l.text().chars().collect();
        if chars.len() <= MIN_COL {
            continue;
        }
        long += 1;
        for (i, c) in chars.iter().enumerate().skip(MIN_COL) {
            if *c == '│' {
                *counts.entry(i).or_default() += 1;
            }
        }
    }
    let Some((&col, &n)) = counts.iter().max_by_key(|(c, n)| (**n, std::cmp::Reverse(**c))) else { return };
    if n < 8 || n * 2 < long {
        return;
    }
    for l in lines.iter_mut() {
        if l.text().chars().nth(col) != Some('│') {
            continue;
        }
        cut(l, col);
        for s in l.spans.iter_mut() {
            s.bg = None;
        }
        trim_line(l);
    }
}

/// Keeps the first `col` characters.
fn cut(line: &mut Line, col: usize) {
    let mut left = col;
    let mut out = Vec::new();
    for mut s in line.spans.drain(..) {
        if left == 0 {
            break;
        }
        let n = s.text.chars().count();
        if n > left {
            s.text = s.text.chars().take(left).collect();
            left = 0;
        } else {
            left -= n;
        }
        out.push(s);
    }
    line.spans = out;
}

/// Drops trailing unstyled whitespace (tmux pads lines to the pane width).
fn trim_line(line: &mut Line) {
    while let Some(last) = line.spans.last_mut() {
        if last.bg.is_some() || last.style & style::INVERSE != 0 {
            break;
        }
        let t = last.text.trim_end().len();
        last.text.truncate(t);
        if last.text.is_empty() {
            line.spans.pop();
        } else {
            break;
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Pen {
    fg: Option<u32>,
    bg: Option<u32>,
    style: u8,
}

impl Pen {
    fn sgr(&mut self, params: &str) {
        let nums: Vec<u32> =
            if params.is_empty() { vec![0] } else { params.split([';', ':']).map(|p| p.parse().unwrap_or(0)).collect() };
        let mut i = 0;
        while i < nums.len() {
            let n = nums[i];
            match n {
                0 => *self = Pen::default(),
                1 => self.style |= style::BOLD,
                2 => self.style |= style::DIM,
                3 => self.style |= style::ITALIC,
                4 => self.style |= style::UNDERLINE,
                7 => self.style |= style::INVERSE,
                22 => self.style &= !(style::BOLD | style::DIM),
                23 => self.style &= !style::ITALIC,
                24 => self.style &= !style::UNDERLINE,
                27 => self.style &= !style::INVERSE,
                30..=37 => self.fg = Some(PALETTE[(n - 30) as usize]),
                90..=97 => self.fg = Some(PALETTE[(n - 90 + 8) as usize]),
                40..=47 => self.bg = Some(PALETTE[(n - 40) as usize]),
                100..=107 => self.bg = Some(PALETTE[(n - 100 + 8) as usize]),
                39 => self.fg = None,
                49 => self.bg = None,
                38 | 48 => {
                    let color = match nums.get(i + 1) {
                        Some(5) => {
                            let c = nums.get(i + 2).copied().map(xterm256);
                            i += 2;
                            c
                        }
                        Some(2) => {
                            let rgb = (nums.get(i + 2), nums.get(i + 3), nums.get(i + 4));
                            i += 4;
                            match rgb {
                                (Some(r), Some(g), Some(b)) => Some((r & 255) << 16 | (g & 255) << 8 | (b & 255)),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if n == 38 {
                        self.fg = color;
                    } else {
                        self.bg = color;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

const PALETTE: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666, 0xf14c4c, 0x23d18b,
    0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

fn xterm256(n: u32) -> u32 {
    match n {
        0..=15 => PALETTE[n as usize],
        16..=231 => {
            let n = n - 16;
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            level(n / 36) << 16 | level((n / 6) % 6) << 8 | level(n % 6)
        }
        232..=255 => {
            let g = 8 + (n - 232) * 10;
            g << 16 | g << 8 | g
        }
        _ => 0xffffff,
    }
}

/// How a choice is picked. On the wire (`Choice::key`) a digit "1".."9" or "~N".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceKey {
    /// Its number: the digit picks it.
    Numbered(u32),
    /// The Nth line of a picker without numbers: the cursor walks there, then Enter.
    Cursor(usize),
}

impl ChoiceKey {
    pub fn parse(key: &str) -> Option<ChoiceKey> {
        match key.strip_prefix('~') {
            Some(n) => n.parse().ok().map(ChoiceKey::Cursor),
            None => key.parse().ok().map(ChoiceKey::Numbered),
        }
    }

    pub fn wire(self) -> String {
        match self {
            ChoiceKey::Numbered(n) => n.to_string(),
            ChoiceKey::Cursor(n) => format!("~{n}"),
        }
    }
}

/// What the bottom of the screen says about the agent.
pub struct Reading {
    pub status: Status,
    pub choices: Vec<Choice>,
    /// The question above the choices, if any (for the push text).
    pub question: Option<String>,
    /// The spinner line while a turn runs, cleaned up: "Billowing… 7m 26s".
    pub activity: Option<String>,
}

/// Claude Code's permission mode, off its footer: "auto", "acceptEdits", "plan", "bypass", or
/// "default" when the footer shows none (just the shortcuts hint).
pub fn mode(lines: &[Line]) -> Option<String> {
    let bottom: Vec<String> = lines.iter().rev().take(8).map(|l| l.text().to_lowercase()).collect();
    for t in &bottom {
        if t.contains("auto mode on") {
            return Some("auto".into());
        }
        if t.contains("accept edits on") {
            return Some("acceptEdits".into());
        }
        if t.contains("plan mode on") {
            return Some("plan".into());
        }
        if t.contains("bypass permissions on") {
            return Some("bypass".into());
        }
        if t.contains("? for shortcuts") {
            return Some("default".into());
        }
    }
    None
}

/// Antigravity's "esc to cancel" appears in completion menus too. A running turn
/// has a spinner above the input. Its trust dialog has a cursor, never digit keys.
pub fn read_agent(lines: &[Line], title: &str, agent: &str) -> Reading {
    if agent != "agy" {
        return read(lines, title);
    }
    let mut bottom: Vec<_> = lines.iter().rev().map(Line::text).filter(|s| !s.trim().is_empty()).take(24).collect();
    bottom.reverse();
    let rows: Vec<_> = bottom.iter().map(|s| s.trim()).collect();
    let mut reading = Reading { status: Status::Idle, choices: vec![], question: None, activity: None };
    if let Some(footer) = rows.iter().rposition(|s| s.ends_with("enter Confirm"))
        && rows.len() - footer <= 2
    {
        // Never let an unrecognised confirmation receive a pasted prompt and Enter.
        reading.status = Status::Blocked;
        if let Some((question, choices)) = agy_trust(&rows[..footer]) {
            reading.question = Some(question);
            reading.choices = choices;
        }
    } else if crate::agy::asking(lines) {
        reading.status = Status::Blocked;
    } else if rows.last().is_some_and(|s| s.starts_with("esc to cancel"))
        && rows.iter().rev().skip(1).take(12).any(|s| s.starts_with(is_spinner))
    {
        reading.status = Status::Working;
    }
    reading
}

/// The same question appears for every folder. Include the path in the question the
/// phone sends back, so yesterday's answer cannot approve a different workspace.
fn agy_trust(rows: &[&str]) -> Option<(String, Vec<Choice>)> {
    let labels = ["Yes, I trust this folder", "No, exit"];
    let (above, options) = rows.split_at_checked(rows.len().checked_sub(2)?)?;
    if options.iter().filter(|s| s.starts_with("> ")).count() != 1
        || !options.iter().zip(labels).all(|(s, label)| s.strip_prefix("> ").unwrap_or(s) == label)
    {
        return None;
    }
    let start = above.iter().rposition(|s| *s == "Accessing workspace:")? + 1;
    let question = "Do you trust the contents of this project?";
    let end = (start + 1..above.len()).find(|&i| above[i..].join(" ").starts_with(question))?;
    let path = above[start..end].concat();
    if !path.starts_with('/') {
        return None;
    }
    let choices = labels.iter().enumerate().map(|(i, label)| Choice {
        key: ChoiceKey::Cursor(i + 1).wire(), label: label.to_string(), selected: options[i].starts_with("> "),
    }).collect();
    Some((format!("{question}\n{path}"), choices))
}

/// Reads status from the visible screen (and the terminal title, when known).
/// Claude Code and Codex both show "esc to interrupt" on their spinner line while a turn
/// runs; questions and approvals are numbered options with a cursor (❯ or ›) on one of them.
pub fn read(lines: &[Line], title: &str) -> Reading {
    let texts: Vec<String> = lines.iter().map(|l| l.text()).collect();
    let bottom = &texts[texts.len().saturating_sub(30)..];
    let (choices, question) = choices(bottom);
    let working_text = bottom[bottom.len().saturating_sub(12)..].iter().any(|t| status_line(t));
    let working_title = title.chars().next().is_some_and(is_spinner);
    let activity = bottom[bottom.len().saturating_sub(15)..].iter().rev().find_map(|t| activity(t));
    let status = if !choices.is_empty() {
        Status::Blocked
    } else if working_text || working_title || activity.is_some() {
        Status::Working
    } else {
        Status::Idle
    };
    Reading { status, choices, question, activity }
}

/// The agent's own "a turn runs" line, not text that mentions it: a spinner glyph, then
/// words and "esc to interrupt" ("✻ Thinking… (12s · esc to interrupt)", Codex's
/// "• Working (12s • esc to interrupt)").
fn status_line(line: &str) -> bool {
    let s = line.trim().trim_matches(['│', '┃']).trim();
    let glyph = s.chars().next().is_some_and(|c| is_spinner(c) || matches!(c, '•' | '◦' | '*' | '✳'));
    glyph && s.to_lowercase().contains("esc to interrupt")
}

/// "✶ Billowing… (7m 26s · ↓ 11.1k tokens)" → "Billowing… 7m 26s";
/// Codex's "• Working (12s • esc to interrupt)" → "Working 12s".
fn activity(line: &str) -> Option<String> {
    let s = line.trim().trim_end_matches('│').trim();
    let mut chars = s.chars();
    let glyph = chars.next()?;
    if !(is_spinner(glyph) || matches!(glyph, '•' | '*' | '✳')) {
        return None;
    }
    let rest = chars.as_str().trim_start();
    let word = rest.split_whitespace().next()?;
    if !(word.ends_with('…') || word == "Working") || word.chars().count() > 30 {
        return None;
    }
    let paren = rest.find('(').and_then(|i| rest[i + 1..].find(')').map(|j| &rest[i + 1..i + 1 + j]))?;
    let parts: Vec<&str> = paren
        .split(['·', '•'])
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.contains("esc to") && !p.contains("token") && !p.contains("thinking"))
        .take(1)
        .collect();
    Some(if parts.is_empty() { word.to_string() } else { format!("{word} {}", parts[0]) })
}

/// Spinner glyphs Claude Code puts at the start of the terminal title while working
/// (idle is ✳).
fn is_spinner(c: char) -> bool {
    matches!(c, '\u{2800}'..='\u{28ff}' | '◐' | '◓' | '◑' | '◒' | '·' | '✢' | '✶' | '✻' | '✽')
}

fn choices(lines: &[String]) -> (Vec<Choice>, Option<String>) {
    // Find the last block of consecutive "N. label" lines starting at 1 with a cursor on one.
    let parse = |t: &str| -> Option<(bool, u32, String)> {
        let s = t.trim_start_matches([' ', '│', '┃']);
        let (selected, rest) = match s.chars().next()? {
            '❯' | '›' | '>' | '▶' | '→' => (true, s[s.chars().next()?.len_utf8()..].trim_start()),
            _ => (false, s),
        };
        let dot = rest.find(['.', ')'])?;
        let n: u32 = rest[..dot].parse().ok()?;
        let label = rest[dot + 1..].trim().trim_end_matches('│').trim();
        if !(1..=9).contains(&n) || label.is_empty() || !rest[dot + 1..].starts_with(' ') {
            return None;
        }
        Some((selected, n, label.to_string()))
    };
    // A cursor of ❯ (Claude) or ▶ → is a picker's own. Codex's › also starts its composer
    // and your messages in its history ("› 1. fix the login"): with it the block must end in
    // the picker's footer ("Press enter to confirm or esc to cancel").
    let footer_below = |last: usize| {
        lines[last + 1..].iter().take(5).any(|t| {
            let l = t.to_lowercase();
            l.contains("enter to") || l.contains("esc to") || l.contains("to confirm") || l.contains("to select")
        })
    };
    let cursor_ok = |run: &[(usize, bool, u32, String)]| {
        let Some(at) = run.iter().find(|r| r.1) else { return false };
        let glyph = lines[at.0].trim_start_matches([' ', '│', '┃']).chars().next();
        !matches!(glyph, Some('›' | '>')) || footer_below(run.last().unwrap().0)
    };
    let mut best: Vec<(usize, bool, u32, String)> = Vec::new();
    let mut run: Vec<(usize, bool, u32, String)> = Vec::new();
    for (i, t) in lines.iter().enumerate() {
        match parse(t) {
            Some((sel, n, label)) if n as usize == run.len() + 1 => run.push((i, sel, n, label)),
            Some((sel, 1, label)) => run = vec![(i, sel, 1, label)],
            // Option descriptions wrap onto indented lines under an option.
            None if !run.is_empty() && t.starts_with("     ") && !t.trim().is_empty() => {}
            _ => {
                if run.len() >= 2 && cursor_ok(&run) {
                    best = std::mem::take(&mut run);
                }
                run.clear();
            }
        }
    }
    if run.len() >= 2 && cursor_ok(&run) {
        best = run;
    }
    if best.is_empty() {
        return cursor_list(lines).unwrap_or_default();
    }
    // A live question sits at the bottom: below the last option only a short footer
    // ("Press enter to confirm", the box's border). Older ones are history.
    let last = best.last().unwrap().0;
    if lines[last + 1..].iter().filter(|t| !t.trim().is_empty()).count() > 4 {
        return (vec![], None);
    }
    let first = best[0].0;
    let question = lines[..first].iter().rev().map(|t| t.trim().trim_matches('│').trim()).find(|t| !t.is_empty() && !t.chars().all(|c| "─━-═╭╮╰╯ ".contains(c))).map(String::from);
    let choices = best
        .into_iter()
        .map(|(_, selected, n, label)| Choice { key: ChoiceKey::Numbered(n).wire(), label, selected })
        .collect();
    (choices, question)
}

/// A picker without numbers (Claude's "trust this folder?"): options in one column, a
/// cursor on one, "Enter to confirm" under them. Its keys are "~1", "~2"…: answered by
/// moving the cursor, not by a digit.
fn cursor_list(lines: &[String]) -> Option<(Vec<Choice>, Option<String>)> {
    let clean = |t: &str| t.trim_start_matches(['│', '┃']).trim_end().trim_end_matches(['│', '┃']).trim_end().to_string();
    let footer = lines.iter().rposition(|t| {
        let l = t.to_lowercase();
        l.contains("enter to confirm") || l.contains("enter to select")
    })?;
    // (label column, label, has the cursor)
    let item = |t: &str| -> Option<(usize, String, bool)> {
        let t = clean(t);
        let lead = t.chars().take_while(|c| *c == ' ').count();
        let rest: String = t.chars().skip(lead).collect();
        let first = rest.chars().next()?;
        if matches!(first, '❯' | '›') {
            let label = rest[first.len_utf8()..].trim_start();
            let col = t.chars().count() - label.chars().count();
            (!label.is_empty()).then(|| (col, label.to_string(), true))
        } else {
            (lead > 0).then(|| (lead, rest.trim_end().to_string(), false))
        }
    };
    let cur = (footer.saturating_sub(10)..footer).rev().find(|&i| item(&lines[i]).is_some_and(|x| x.2))?;
    let col = item(&lines[cur])?.0;
    let same = |i: usize| item(&lines[i]).filter(|x| x.0 == col && !x.1.is_empty());
    let mut first = cur;
    while first > 0 && same(first - 1).is_some() {
        first -= 1;
    }
    let mut last = cur;
    while last + 1 < footer && same(last + 1).is_some() {
        last += 1;
    }
    if last == first || last - first > 8 || lines[last + 1..footer].iter().filter(|t| !clean(t).trim().is_empty()).count() > 2 {
        return None;
    }
    let choices = (first..=last)
        .enumerate()
        .map(|(n, i)| {
            let (_, label, selected) = item(&lines[i]).unwrap();
            Choice { key: ChoiceKey::Cursor(n + 1).wire(), label, selected }
        })
        .collect();
    // The question is the nearest line asking something; a link ("Security guide") may sit between.
    let above: Vec<String> = lines[..first].iter().rev().map(|t| clean(t).trim().to_string()).filter(|t| !t.is_empty() && !t.chars().all(|c| "─━-═╭╮╰╯ ".contains(c))).take(6).collect();
    let question = above.iter().find(|t| t.contains('?')).or(above.first()).cloned();
    Some((choices, question))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_turn_and_picker() {
        let read = |s: &str| read_agent(&parse(s), "", "agy");
        assert_eq!(read("⢿ Generating...\n───\n>\n───\nesc to cancel   auto · Gemini").status, Status::Working);
        assert_eq!(read("> /compact\n  ↑/↓ Navigate · enter Select · tab Complete\nesc to cancel").status, Status::Idle);
        let trust = "Accessing workspace:\n/project/one\nDo you trust the contents of this\nproject?\n  Yes, I trust this folder\n> No, exit\n  ↑/↓ Navigate · enter Confirm\n Gemini";
        let r = read(trust);
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(r.choices[1].key, "~2");
        assert_ne!(r.question, read(&trust.replace("/one", "/two")).question);
        let other = read(&trust.replace("No, exit", "Something else"));
        assert_eq!(other.status, Status::Blocked);
        assert!(other.choices.is_empty());
        assert!(r.choices[1].selected);
        assert_eq!(read(&format!("{trust}\n>\n? for shortcuts")).status, Status::Idle);
    }

    #[test]
    fn trust_dialog_is_a_question() {
        let screen = "────────────\n Accessing workspace:\n /Users/me/mau\n Quick safety check: Is this a project you created or one you trust?\n Claude Code'll be able to read, edit, and execute files here.\n Security guide\n ❯ No, exit\n   Yes, I trust this folder\n Enter to confirm · Esc to cancel\n";
        let lines: Vec<String> = screen.lines().map(String::from).collect();
        let (c, q) = choices(&lines);
        assert_eq!(c.iter().map(|c| (c.key.as_str(), c.label.as_str(), c.selected)).collect::<Vec<_>>(), vec![("~1", "No, exit", true), ("~2", "Yes, I trust this folder", false)]);
        assert!(q.as_deref().is_some_and(|q| q.starts_with("Quick safety check")), "{q:?}");
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.text()).collect()
    }

    #[test]
    fn parses_colors_and_trims() {
        let lines = parse("\x1b[1;31mred\x1b[0m plain   \n\x1b[38;2;1;2;3mrgb\x1b[39m\n\n\n");
        assert_eq!(texts(&lines), vec!["red plain", "rgb"]);
        assert_eq!(lines[0].spans[0].fg, Some(0xcd3131));
        assert_eq!(lines[0].spans[0].style, style::BOLD);
        assert_eq!(lines[1].spans[0].fg, Some(0x010203));
    }

    #[test]
    fn skips_osc_and_other_csi() {
        let lines = parse("\x1b]0;title\x07a\x1b[2Kb\x1b[?25lc");
        assert_eq!(texts(&lines), vec!["abc"]);
    }

    fn screen(s: &str) -> Vec<Line> {
        parse(s)
    }

    #[test]
    fn claude_permission_dialog() {
        let s = "╭──────╮\n│ Bash command │\n│   rm -rf build │\n│ Do you want to proceed? │\n│ ❯ 1. Yes │\n│   2. Yes, and don't ask again for rm commands │\n│   3. No, and tell Claude what to do differently (esc) │\n╰──────╯\n";
        let r = read(&screen(s), "✳ x");
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(r.choices.len(), 3);
        assert_eq!(r.choices[0].label, "Yes");
        assert!(r.choices[0].selected);
        assert_eq!(r.question.as_deref(), Some("Do you want to proceed?"));
        // The answers the phone gives through Claude's hook.
        assert_eq!(crate::hooks::plain_answer(&r.choices[0].label), Some(true));
        assert_eq!(crate::hooks::plain_answer(&r.choices[2].label), Some(false));
        assert_eq!(crate::hooks::plain_answer(&r.choices[1].label), None);
    }

    #[test]
    fn claude_permission_dialog_without_a_box() {
        let s = "⏺ Bash(touch x)\n╌╌╌╌╌╌╌╌\n Bash command\n   touch x\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and always allow access to /tmp/proj from this\n      project\n   3. Yes, and switch to auto mode · auto mode handles these prompts for you\n   4. No\n Esc to cancel · Tab to amend\n";
        let r = read(&screen(s), "✳ x");
        assert_eq!(r.status, Status::Blocked);
        let labels: Vec<_> = r.choices.iter().map(|c| (c.key.as_str(), crate::hooks::plain_answer(&c.label))).collect();
        assert_eq!(labels, [("1", Some(true)), ("2", None), ("3", None), ("4", Some(false))]);
    }

    #[test]
    fn codex_approval() {
        let s = "Would you like to run the following command?\n\n  $ cargo test\n\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask again for this command (a)\n  3. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";
        let r = read(&screen(s), "");
        assert_eq!(r.status, Status::Blocked);
        assert_eq!(r.choices.len(), 3);
    }

    #[test]
    fn numbered_list_without_cursor_is_not_a_question() {
        let s = "Plan:\n1. Do this\n2. Do that\n\n> \n";
        let r = read(&screen(s), "✳ x");
        assert_eq!(r.status, Status::Idle);
    }

    #[test]
    fn working() {
        let r = read(&screen("output\n✻ Thinking… (12s · esc to interrupt)\n> \n"), "");
        assert_eq!(r.status, Status::Working);
        let r = read(&screen("output\n> \n"), "⠂ Task");
        assert_eq!(r.status, Status::Working);
        let r = read(&screen("output\n> \n"), "✳ Task");
        assert_eq!(r.status, Status::Idle);
    }

    #[test]
    fn text_about_interrupting_is_not_work() {
        // An agent's reply that quotes the hint, at the bottom of an idle screen.
        let s = "⏺ The scan checks for \"esc to interrupt\" in the last lines.\n  esc to interrupt is matched case-insensitively\n\n> \n  ? for shortcuts\n";
        assert_eq!(read(&screen(s), "✳ x").status, Status::Idle);
        let s = "  if t.contains(\"esc to interrupt\") {\n\n> \n";
        assert_eq!(read(&screen(s), "").status, Status::Idle);
        // The real thing, from either agent.
        assert_eq!(read(&screen("out\n✻ Pondering… (esc to interrupt)\n> \n"), "").status, Status::Working);
        assert_eq!(read(&screen("out\n◦ Working (3s • esc to interrupt)\n\n› \n"), "").status, Status::Working);
    }

    #[test]
    fn codex_composer_is_not_a_picker() {
        // Your own numbered message in Codex's history, under its › prompt, and the composer.
        let s = "› 1. fix the login\n  2. add tests\n\n• Working on it.\n\n› Implement {feature}\n\n  ⏎ send   ⌃J newline   ⌃T transcript\n";
        let r = read(&screen(s), "");
        assert!(r.choices.is_empty(), "{:?}", r.choices.iter().map(|c| &c.label).collect::<Vec<_>>());
        assert_eq!(r.status, Status::Idle);
        let s = "› 1. fix the login\n  2. add tests\n";
        assert!(read(&screen(s), "").choices.is_empty());
    }

    #[test]
    fn choice_keys() {
        for k in ["1", "9", "~1", "~12"] {
            assert_eq!(ChoiceKey::parse(k).unwrap().wire(), k);
        }
        assert_eq!(ChoiceKey::parse("~3"), Some(ChoiceKey::Cursor(3)));
        assert_eq!(ChoiceKey::parse("Enter"), None);
    }

    #[test]
    fn side_panel_is_cut() {
        let mut lines: Vec<Line> = (0..20)
            .map(|i| parse(&format!("text {i:02}{}\x1b[2m│\x1b[0m panel stuff", " ".repeat(60)))[0].clone())
            .collect();
        lines.insert(0, parse("before the panel")[0].clone());
        drop_side_panel(&mut lines);
        assert_eq!(lines[0].text(), "before the panel");
        assert_eq!(lines[1].text(), "text 00");
        assert_eq!(lines[20].text(), "text 19");
    }

    #[test]
    fn table_rules_stay() {
        let mut lines: Vec<Line> = (0..20).map(|i| parse(&format!("│ a{i} │ b │"))[0].clone()).collect();
        let before: Vec<String> = lines.iter().map(|l| l.text()).collect();
        drop_side_panel(&mut lines);
        assert_eq!(before, lines.iter().map(|l| l.text()).collect::<Vec<_>>());
    }

    #[test]
    fn activity_line() {
        assert_eq!(activity("✶ Billowing… (7m 26s · ↓ 11.1k tokens)").as_deref(), Some("Billowing… 7m 26s"));
        assert_eq!(activity("✽ Shimmying… (2m 27s · ↓ 9.0k tokens)        │").as_deref(), Some("Shimmying… 2m 27s"));
        assert_eq!(activity("• Working (12s • esc to interrupt)").as_deref(), Some("Working 12s"));
        assert_eq!(activity("⏺ Rerunning smoke test · 1m 2s"), None);
        assert_eq!(activity("* Note (see below)"), None);
        let lines = parse("hello\n\n✻ Cooking… (3s · ↓ 1 tokens)\n\n❯\n");
        let r = read(&lines, "");
        assert_eq!(r.status, Status::Working);
        assert_eq!(r.activity.as_deref(), Some("Cooking… 3s"));
    }
}
