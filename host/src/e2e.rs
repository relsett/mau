//! End to end: a private tmux server running the fake agent, this host, and the phone's
//! Rust client talking to it through our relay — the same path the app uses.
//! Needs the network (relay.driftstatic.com). `cargo test -p mau-host e2e -- --nocapture`

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use mau_core::{
    CancelToken, ConnState, Listener, Mau, SessionListener,
    proto::{ChatItem, Choice, Meta, Role, SessionInfo, StepState, Status, ToolState},
};

use crate::{sessions::Backends, tmux::Tmux};

#[derive(Default)]
struct App {
    sessions: Mutex<Vec<SessionInfo>>,
    usage: Mutex<Vec<mau_core::proto::AgentUsage>>,
    online: Mutex<bool>,
    unpaired: Mutex<bool>,
    moves: Mutex<Vec<Option<mau_core::Relay>>>,
}

impl Listener for App {
    fn connection(&self, state: ConnState) {
        *self.online.lock().unwrap() = matches!(state, ConnState::Online { .. });
        if state == ConnState::Unpaired {
            *self.unpaired.lock().unwrap() = true;
        }
    }
    fn sessions(&self, list: Vec<SessionInfo>) {
        *self.sessions.lock().unwrap() = list;
    }
    fn usage(&self, usage: Vec<mau_core::proto::AgentUsage>) {
        *self.usage.lock().unwrap() = usage;
    }
    fn relay_moved(&self, relay: Option<mau_core::Relay>) {
        self.moves.lock().unwrap().push(relay);
    }
}

#[derive(Default)]
struct View {
    chat: Mutex<Vec<ChatItem>>,
    state: Mutex<(Option<Status>, Vec<Choice>)>,
    activity: Mutex<Option<String>>,
    question: Mutex<Option<String>>,
    form: Mutex<Option<mau_core::proto::QuestionForm>>,
    meta: Mutex<Meta>,
    statuses: Mutex<Vec<Status>>,
}

impl SessionListener for View {
    fn chat(&self, items: Vec<ChatItem>, reset: bool, _key: Option<String>, _resume: u64) {
        let mut chat = self.chat.lock().unwrap();
        if reset {
            chat.clear();
        }
        for i in items {
            match chat.iter_mut().find(|c| c.idx == i.idx) {
                Some(c) => *c = i,
                None => chat.push(i),
            }
        }
    }
    fn state(&self, status: Status, choices: Vec<Choice>, activity: Option<String>, question: Option<String>, form: Option<mau_core::proto::QuestionForm>) {
        *self.form.lock().unwrap() = form;
        *self.activity.lock().unwrap() = activity;
        *self.question.lock().unwrap() = question;
        self.statuses.lock().unwrap().push(status);
        *self.state.lock().unwrap() = (Some(status), choices);
    }
    fn meta(&self, meta: Meta) {
        *self.meta.lock().unwrap() = meta;
    }
    fn gone(&self) {}
}

impl View {
    fn has(&self, role: Role, text: &str) -> bool {
        self.chat.lock().unwrap().iter().any(|i| i.role == role && i.text == text)
    }

    fn tool(&self, text: &str) -> Option<ToolState> {
        self.chat.lock().unwrap().iter().rev().find(|i| i.text == text).and_then(|i| i.tool.as_ref()).map(|t| t.state)
    }

    fn status(&self) -> Option<Status> {
        self.state.lock().unwrap().0
    }
}

/// What the agent's pane shows on the Mac (the phone no longer gets a terminal).
async fn screen(tmux: &Tmux, id: &str) -> String {
    tmux.capture(id.trim_start_matches("tmux:"), 2000).await.unwrap_or_default()
}

/// Waits until the agent's screen on the Mac contains `text`.
async fn on_screen(what: &str, secs: u64, tmux: &Tmux, id: &str, text: &str) {
    let started = Instant::now();
    while !screen(tmux, id).await.contains(text) {
        assert!(started.elapsed() < Duration::from_secs(secs), "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("  ok after {:.1}s: {what}", started.elapsed().as_secs_f64());
}

async fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let started = Instant::now();
    while !f() {
        assert!(started.elapsed() < Duration::from_secs(secs), "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("  ok after {:.1}s: {what}", started.elapsed().as_secs_f64());
}

fn now_ms() -> i64 {
    crate::sessions::now_ms()
}

fn fake_agent() -> String {
    format!("python3 {}/../scripts/fake-agent/claude", env!("CARGO_MANIFEST_DIR"))
}

#[tokio::test(flavor = "multi_thread")]
async fn e2e_tmux_fake_agent() {
    let socket = format!("mau-e2e-{}", std::process::id());
    let tmux = Tmux { socket: Some(socket.clone()) };
    let dir = std::env::temp_dir().join(&socket);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: set before any thread reads them; only this test uses them. The stand-in agent
    // writes a Claude-format transcript there and registers itself like `claude agents`.
    unsafe {
        std::env::set_var("MAU_AGENT_COMMAND", fake_agent());
        std::env::set_var("MAU_CLAUDE_PROJECTS", dir.join("projects"));
        std::env::set_var("MAU_AGY_HOME", dir.join("agy"));
        std::env::set_var("MAU_CLAUDE_AGENTS_DIR", dir.join("agents"));
        std::env::set_var("FAKE_WRITE_DELAY", "0.3");
        std::env::set_var("MAU_CLAUDE_STATUS", dir.join("status"));
        std::env::set_var("MAU_CLAUDE_HOOKS", dir.join("hooks"));
        // Where the stand-in agent puts its background task output.
        std::env::set_var("MAU_CLAUDE_TMP", "/private/tmp/claude-fake");
        std::env::set_var("MAU_CONFIG_DIR", dir.join("config"));
        std::env::set_var("MAU_UPLOADS_DIR", dir.join(".config/mau/uploads"));
        std::env::set_var("MAU_DICTATIONS_DIR", dir.join("dictations"));
    }
    tmux.new_session("fake", dir.to_str().unwrap(), &fake_agent()).await.unwrap();

    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let config = dir.join("config");
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(config.clone()).secret().unwrap(), None);
    let router = crate::start(secret, crate::BindIp::Any, Backends { tmux: tmux.clone(), herdr: None, herdr_gui: None, codex_app: None, external: None }, config.clone()).await.unwrap();

    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    until("fake session listed", 15, || {
        app.sessions.lock().unwrap().iter().any(|s| s.title == "Fake session" && s.agent == "claude" && s.backend == "tmux")
    })
    .await;
    let id = app.sessions.lock().unwrap().iter().find(|s| s.title == "Fake session").unwrap().id.clone();

    let view = Arc::new(View::default());
    let watcher = mau.watch(id.clone(), 0, None, view.clone());
    on_screen("FAKE READY on screen", 10, &tmux, &id, "FAKE READY").await;

    mau.send(id.clone(), "hello".into(), true, now_ms()).await.unwrap();
    on_screen("echo", 10, &tmux, &id, "ECHO: hello").await;
    // A message typed long ago (offline) is refused rather than delivered late.
    let stale = now_ms() - mau_core::proto::SEND_MAX_AGE_MS - 1000;
    assert!(mau.send(id.clone(), "stale".into(), true, stale).await.is_err(), "an old message is refused");
    until("chat has the message and the reply", 10, || view.has(Role::User, "hello") && view.has(Role::Assistant, "ECHO: hello")).await;
    assert!(view.chat.lock().unwrap().iter().all(|i| i.at_ms > 0), "every item has a time");
    until("model and context", 10, || {
        let m = view.meta.lock().unwrap();
        m.model.as_deref() == Some("Opus 5.5") && m.context_pct.is_some_and(|p| p > 9.0 && p < 11.0)
    })
    .await;

    // Claude's limits come from its status line (a script saves its input for us).
    std::fs::create_dir_all(dir.join("status")).unwrap();
    let resets = 1_900_000_000i64;
    std::fs::write(
        dir.join("status/other-session.json"),
        format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":34,"resets_at":{resets}}},"seven_day":{{"used_percentage":12.5}}}}}}"#),
    )
    .unwrap();
    until("limits", 10, || {
        let m = view.meta.lock().unwrap();
        m.limits.len() == 2 && m.limits[0].label == "5h" && m.limits[0].used_pct == 34.0 && m.limits[0].resets_ms == resets * 1000
    })
    .await;
    // The same limits reach the sessions screen, once per account.
    until("usage on the sessions stream", 15, || {
        app.usage.lock().unwrap().iter().any(|u| u.agent == "claude" && u.limits.iter().any(|l| l.label == "7d"))
    })
    .await;

    // The plan shows as a plan, not as steps.
    mau.send(id.clone(), "plan".into(), true, now_ms()).await.unwrap();
    until("plan", 10, || {
        let m = view.meta.lock().unwrap();
        m.plan.iter().map(|s| (s.text.as_str(), s.state)).collect::<Vec<_>>()
            == [("Read the code", StepState::Active), ("Write the fix", StepState::Pending), ("Run the tests", StepState::Pending)]
    })
    .await;
    until("planned", 10, || view.has(Role::Assistant, "PLANNED")).await;
    assert!(!view.chat.lock().unwrap().iter().any(|i| i.text.starts_with("Task")), "plan tools are not steps");

    // "Send now": a message queued behind a long turn is taken at once.
    mau.send(id.clone(), "work 20".into(), true, now_ms()).await.unwrap();
    until("long turn", 10, || view.status() == Some(Status::Working)).await;
    mau.send(id.clone(), "right now".into(), true, now_ms()).await.unwrap();
    on_screen("queued", 10, &tmux, &id, "QUEUED: right now").await;
    mau.key(id.clone(), "SendNow".into()).await.unwrap();
    until("taken now", 10, || view.has(Role::Assistant, "NOW: right now")).await;
    mau.key(id.clone(), "Escape".into()).await.unwrap();
    until("long turn stopped", 10, || view.status() == Some(Status::Idle)).await;

    // A form the screen does not show as a question still blocks the session: the transcript says so.
    mau.send(id.clone(), "quietform".into(), true, now_ms()).await.unwrap();
    until("quiet form blocks", 10, || {
        view.status() == Some(Status::Blocked) && view.form.lock().unwrap().as_ref().is_some_and(|f| f.questions[0].question == "Which name?")
    })
    .await;
    until("listed as blocked", 5, || app.sessions.lock().unwrap().iter().any(|s| s.id == id && s.status == Status::Blocked)).await;
    // A message typed meanwhile closes the form and arrives as a message, not as an answer.
    mau.send(id.clone(), "hello after the form".into(), true, now_ms()).await.unwrap();
    until("quiet form closed", 10, || view.has(Role::Assistant, "QUIET DONE") && view.form.lock().unwrap().is_none()).await;
    until("message after the form", 10, || view.has(Role::User, "hello after the form")).await;

    // What the agent leaves running in the background shows until Claude Code says it ended.
    mau.send(id.clone(), "bg".into(), true, now_ms()).await.unwrap();
    until("background task", 10, || view.meta.lock().unwrap().background.iter().any(|b| b.text == "Run the slow suite" && b.kind == "command")).await;
    let out = view.meta.lock().unwrap().background[0].output.clone().expect("the task's output file");
    let text = mau.task_output(out).await.unwrap();
    assert!(text.ends_with("suite line 50\n") && text.contains("suite line 1\n"), "{text}");
    assert!(mau.task_output("/etc/hosts".into()).await.is_err(), "only Claude Code's task output is readable");
    mau.send(id.clone(), "bgdone".into(), true, now_ms()).await.unwrap();
    until("background task ended", 10, || view.meta.lock().unwrap().background.is_empty()).await;

    // Claude's permission mode: read off its footer, switched with Shift+Tab.
    mau.set_mode(id.clone(), "plan".into()).await.unwrap();
    until("plan mode", 10, || view.meta.lock().unwrap().mode.as_deref() == Some("plan")).await;
    mau.set_mode(id.clone(), "default".into()).await.unwrap();
    until("default mode", 10, || view.meta.lock().unwrap().mode.as_deref() == Some("default")).await;

    // Suggestions: the agent's commands after "/", the project's files after "@".
    let cmds = mau.complete(id.clone(), "/comp".into()).await.unwrap();
    assert!(cmds.iter().any(|c| c.insert == "/compact"), "{cmds:?}");
    std::fs::write(dir.join("notes-for-mau.md"), "x").unwrap();
    let files = mau.complete(id.clone(), "@notes-for".into()).await.unwrap();
    assert!(files.iter().any(|c| c.insert == "@notes-for-mau.md"), "{files:?}");

    // Claude's recap for someone coming back.
    mau.send(id.clone(), "recap".into(), true, now_ms()).await.unwrap();
    until("recap", 10, || view.has(Role::Recap, "RECAP: the login test is fixed; waiting for your review.")).await;

    // A subagent: its step in the chat names it, and its own chat streams from `<id>#<agent>`.
    mau.send(id.clone(), "agent".into(), true, now_ms()).await.unwrap();
    until("agent done", 15, || view.has(Role::Assistant, "AGENT DONE")).await;
    let call = view.chat.lock().unwrap().iter().find(|i| i.text == "Agent: Look around").and_then(|i| i.tool.clone()).expect("agent step");
    assert_eq!(call.state, ToolState::Done);
    let sub_id = format!("{id}#{}", call.agent.expect("the step names its subagent"));
    let sub = Arc::new(View::default());
    let _sw = mau.watch(sub_id.clone(), 0, None, sub.clone());
    until("subagent chat", 10, || {
        sub.has(Role::User, "Find the config") && sub.has(Role::Assistant, "SUB DONE") && sub.tool("Read config.toml") == Some(ToolState::Done)
    })
    .await;
    until("subagent finished", 5, || sub.status() == Some(Status::Idle)).await;
    let read = sub.chat.lock().unwrap().iter().find(|i| i.text == "Read config.toml").unwrap().idx;
    assert_eq!(mau.item(sub_id, read).await.unwrap().text, "Read config.toml");

    // Claude's question form: own text for one question, two picks for the other.
    mau.send(id.clone(), "form".into(), true, now_ms()).await.unwrap();
    until("form", 10, || {
        view.status() == Some(Status::Blocked) && view.form.lock().unwrap().as_ref().is_some_and(|f| f.questions.len() == 2 && f.questions[1].multi)
    })
    .await;
    assert!(mau.answer(id.clone(), "1".into(), None).await.is_err(), "one key cannot answer a form");
    use mau_core::proto::FormAnswer;
    let answers = vec![FormAnswer { picks: vec![], text: Some("Teal, please".into()) }, FormAnswer { picks: vec![1, 3], text: None }];
    mau.answer_form(id.clone(), answers, None).await.unwrap();
    until("form answered", 10, || view.has(Role::Assistant, "FORM: Color=Teal, please; Sizes=S, L")).await;
    until("form gone", 5, || view.form.lock().unwrap().is_none() && view.status() == Some(Status::Idle)).await;
    mau.send(id.clone(), "form".into(), true, now_ms()).await.unwrap();
    until("form again", 10, || view.form.lock().unwrap().is_some()).await;
    let answers = vec![FormAnswer { picks: vec![2], text: None }, FormAnswer { picks: vec![2], text: None }];
    mau.answer_form(id.clone(), answers, None).await.unwrap();
    until("picked", 10, || view.has(Role::Assistant, "FORM: Color=Blue; Sizes=M")).await;

    // Your own name for the session.
    mau.rename(id.clone(), "Мой проект".into()).await.unwrap();
    until("renamed", 5, || app.sessions.lock().unwrap().iter().any(|s| s.id == id && s.title == "Мой проект")).await;
    mau.rename(id.clone(), "".into()).await.unwrap();
    until("name back", 5, || app.sessions.lock().unwrap().iter().any(|s| s.id == id && s.title == "Fake session")).await;

    // A photo for the agent.
    // A JPEG's first bytes: the Mac serves back only what looks like a picture.
    let photo: Vec<u8> = [0xff, 0xd8, 0xff].into_iter().chain((3..700_000u32).map(|i| (i % 251) as u8)).collect();
    let src = dir.join("photo.jpg");
    std::fs::write(&src, &photo).unwrap();
    let saved = mau.upload("IMG_0001.JPG".into(), src.to_string_lossy().into()).await.unwrap();
    assert!(saved.ends_with(".jpg") && !saved.contains(' ') && saved.contains("/.config/mau/uploads/"), "{saved}");
    assert_eq!(std::fs::read(&saved).unwrap(), photo);

    // A dictation kept for training, twice (a retry): one take on the Mac.
    let take: Vec<u8> = (0..64_044u32).map(|i| (i % 253) as u8).collect();
    let src = dir.join("take.wav");
    std::fs::write(&src, &take).unwrap();
    for _ in 0..2 {
        mau.keep_dictation("D1".into(), 1_700_000_000_000, "Запусти тесты в CI".into(), "local".into(), src.to_string_lossy().into()).await.unwrap();
    }
    assert_eq!(std::fs::read(dir.join("dictations/D1.wav")).unwrap(), take);
    let journal = std::fs::read_to_string(dir.join("dictations/journal.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 1, "{journal}");
    let row: serde_json::Value = serde_json::from_str(journal.trim()).unwrap();
    assert_eq!((row["text"].as_str(), row["engine"].as_str(), row["seconds"].as_f64()), (Some("Запусти тесты в CI"), Some("local"), Some(2.0)));
    assert!(mau.keep_dictation("../x".into(), 0, "".into(), "local".into(), src.to_string_lossy().into()).await.is_err());

    // A picture the agent mentions comes back to the phone; other files do not.
    let got = dir.join("fetched.jpg");
    assert_eq!(mau.fetch_image(saved.clone(), got.to_string_lossy().into()).await.unwrap(), photo.len() as u64);
    assert_eq!(std::fs::read(&got).unwrap(), photo);
    let secret = dir.join("notes.txt");
    std::fs::write(&secret, "x").unwrap();
    assert!(mau.fetch_image(secret.to_string_lossy().into(), dir.join("x").to_string_lossy().into()).await.is_err());

    // Multi-line text arrives as one paste.
    mau.send(id.clone(), "first line".into(), true, now_ms()).await.unwrap();
    on_screen("second echo", 10, &tmux, &id, "ECHO: first line").await;

    mau.send(id.clone(), "ask".into(), true, now_ms()).await.unwrap();
    until("question with choices", 10, || {
        let s = view.state.lock().unwrap();
        s.0 == Some(Status::Blocked) && s.1.iter().map(|c| c.label.as_str()).collect::<Vec<_>>() == ["Yes", "No"]
    })
    .await;
    until("session blocked in list", 5, || app.sessions.lock().unwrap().iter().any(|s| s.id == id && s.status == Status::Blocked)).await;
    until("the edit waits in the chat", 5, || view.tool("Edit fake.txt") == Some(ToolState::Running)).await;
    // An answer from a notification lands only on the question it was for.
    let question = view.question.lock().unwrap().clone();
    assert_eq!(question.as_deref(), Some("Do you want to proceed?"));
    assert!(mau.answer(id.clone(), "1".into(), Some("Another question?".into())).await.is_err());
    assert!(mau.answer(id.clone(), "7".into(), question.clone()).await.is_err());
    mau.answer(id.clone(), "1".into(), question).await.unwrap();
    on_screen("answer", 10, &tmux, &id, "ANSWER: 1").await;
    until("the edit is done", 10, || view.tool("Edit fake.txt") == Some(ToolState::Done)).await;
    until("idle again", 10, || view.state.lock().unwrap().0 == Some(Status::Idle)).await;

    mau.send(id.clone(), "work 5".into(), true, now_ms()).await.unwrap();
    until("working", 10, || view.status() == Some(Status::Working)).await;
    until("activity line", 5, || view.activity.lock().unwrap().as_deref().is_some_and(|a| a.starts_with("Working…"))).await;
    until("running step", 5, || view.tool("Fake work") == Some(ToolState::Running)).await;
    // A message sent while the agent works is queued and still shows as yours.
    mau.send(id.clone(), "queued while busy".into(), true, now_ms()).await.unwrap();
    until("queued message in the chat", 10, || view.has(Role::User, "queued while busy")).await;
    on_screen("done", 15, &tmux, &id, "DONE").await;
    until("idle after done", 5, || view.status() == Some(Status::Idle)).await;
    until("step done", 5, || view.tool("Fake work") == Some(ToolState::Done)).await;
    assert!(view.activity.lock().unwrap().is_none(), "no activity once idle");

    // Stop interrupts the turn.
    mau.send(id.clone(), "work 30".into(), true, now_ms()).await.unwrap();
    until("working again", 10, || view.status() == Some(Status::Working)).await;
    mau.key(id.clone(), "Escape".into()).await.unwrap();
    on_screen("interrupted", 10, &tmux, &id, "INTERRUPTED").await;
    until("idle after interrupt", 5, || view.status() == Some(Status::Idle)).await;
    until("interrupt note", 5, || view.has(Role::Note, "Interrupted")).await;
    until("interrupted step failed", 5, || {
        view.chat.lock().unwrap().iter().rfind(|i| i.text == "Fake work").and_then(|i| i.tool.as_ref()).map(|t| t.state)
            == Some(ToolState::Failed)
    })
    .await;
    // The stopped prompt is back in the agent's box: the next message still goes as itself.
    on_screen("the stopped prompt back in the box", 5, &tmux, &id, "> work 30").await;
    mau.send(id.clone(), "after the stop".into(), true, now_ms()).await.unwrap();
    until("the message after Stop arrives alone", 10, || view.has(Role::Assistant, "ECHO: after the stop")).await;
    assert!(view.has(Role::User, "after the stop"), "joined to the stopped prompt");

    // A long chat.
    mau.send(id.clone(), "chat 300".into(), true, now_ms()).await.unwrap();
    until("long chat", 15, || view.has(Role::Assistant, "reply 300") && view.has(Role::User, "question 1")).await;

    watcher.stop();

    let folders = mau.folders().await.unwrap();
    assert!(folders.iter().any(|f| f.ends_with(&socket)), "folders: {folders:?}");

    // Past conversations: the fake's own transcript is not "past" while its pane runs.
    let past = mau.recent().await.unwrap();
    assert!(past.iter().all(|p| !id.is_empty() && p.title != "hello"), "an open session is listed as past");
    let new_id = mau.new_session("claude".into(), dir.to_str().unwrap().into(), None, None, None, None, None, None).await.unwrap();
    assert!(new_id.starts_with("tmux:%"), "{new_id}");
    on_screen("new session ready", 20, &tmux, &new_id, "FAKE READY").await;
    mau.close(new_id.clone()).await.unwrap();
    until("closed", 10, || !app.sessions.lock().unwrap().iter().any(|s| s.id == new_id)).await;

    // The QR worked once: another phone with the same ticket is turned away.
    let other = Arc::new(App::default());
    let stranger = Mau::new(ticket.clone(), None, None, None, vec![], other.clone()).unwrap();
    until("stranger refused", 30, || *other.unpaired.lock().unwrap()).await;
    assert!(other.sessions.lock().unwrap().is_empty(), "a refused phone saw sessions");
    stranger.stop();
    // Forgetting the paired phone hangs up on it, and it is refused from then on.
    let gone = crate::pairing::Pairing::new(config.clone()).forget("all").unwrap();
    assert_eq!(gone.len(), 1, "exactly one phone was paired");
    until("forgotten phone refused", 30, || *app.unpaired.lock().unwrap()).await;

    mau.stop();
    router.shutdown().await.unwrap();
    tmux.kill_server().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Read-only check against the real Herdr on this Mac:
/// `MAU_LIVE_ID=herdr:wS:p9 cargo test -p mau-host live_watch -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_watch() {
    let id = std::env::var("MAU_LIVE_ID").expect("MAU_LIVE_ID");
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let dir = std::env::temp_dir().join("mau-live");
    std::fs::create_dir_all(&dir).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let backends = Backends { tmux: Tmux::default(), herdr: Some(crate::herdr::Herdr::default()), herdr_gui: None, codex_app: None, external: None };
    let router = crate::start(secret, crate::BindIp::Any, backends, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    until("listed", 15, || app.sessions.lock().unwrap().iter().any(|s| s.id == id)).await;
    let view = Arc::new(View::default());
    let started = Instant::now();
    let _w = mau.watch(id.clone(), 0, None, view.clone());
    until("chat", 15, || !view.chat.lock().unwrap().is_empty()).await;
    eprintln!("first content in {:.2}s", started.elapsed().as_secs_f64());
    tokio::time::sleep(Duration::from_secs(5)).await;
    eprintln!("{} chat items, state {:?}, meta {:?}", view.chat.lock().unwrap().len(), view.state.lock().unwrap().0, view.meta.lock().unwrap());
    mau.stop();
    router.shutdown().await.unwrap();
}

/// Stop, then a message, with the real agent in a new Herdr session (closed at the end): the
/// message reaches the agent alone, not joined to the stopped prompt put back in its box.
/// `MAU_LIVE_AGENT=claude MAU_LIVE_CWD=~/mau-sandbox/run1 cargo test -p mau-host live_stop_then_send -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_stop_then_send() {
    let agent = std::env::var("MAU_LIVE_AGENT").unwrap_or_else(|_| "claude".into());
    let cwd = std::env::var("MAU_LIVE_CWD").expect("MAU_LIVE_CWD");
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let dir = std::env::temp_dir().join("mau-live");
    std::fs::create_dir_all(&dir).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let herdr = crate::herdr::Herdr::default();
    let backends = Backends { tmux: Tmux::default(), herdr: Some(herdr.clone()), herdr_gui: None, codex_app: None, external: None };
    let router = crate::start(secret, crate::BindIp::Any, backends, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    let id = mau.new_session(agent.clone(), cwd, None, None, None, None, None, None).await.unwrap();
    let pane = id.trim_start_matches("herdr:").to_string();
    let view = Arc::new(View::default());
    let _w = mau.watch(id.clone(), 0, None, view.clone());
    let stopped = "Think hard about the best name for a cat, then write a long poem about it";
    let next = "Reply with the single word OK";
    // Each step may fail; the session is closed all the same.
    let run = async {
        reached("idle", 30, || view.status() == Some(Status::Idle)).await?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        mau.send(id.clone(), stopped.into(), true, now_ms()).await.map_err(|e| e.to_string())?;
        reached("working", 20, || view.status() == Some(Status::Working)).await?;
        // Oh My Pi puts back what was queued for the turn it stops (Claude Code goes on with it).
        if agent == "omp" {
            mau.send(id.clone(), "and one about birds".into(), true, now_ms()).await.map_err(|e| e.to_string())?;
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
        mau.key(id.clone(), "Escape".into()).await.map_err(|e| e.to_string())?;
        reached("stopped", 20, || view.status() == Some(Status::Idle)).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let screen = herdr.read(&pane, 80, false).await.unwrap_or_default();
        // Claude Code puts the prompt back only when stopped before it answered.
        eprintln!("the stopped prompt back in the box: {}", screen.lines().any(|l| l.trim_start().starts_with(['❯', '╰']) && (l.contains("Think hard") || l.contains("birds"))));
        mau.send(id.clone(), next.into(), true, now_ms()).await.map_err(|e| e.to_string())?;
        reached("the next message, alone", 60, || view.has(Role::User, next)).await
    };
    let r = run.await;
    mau.close(id.clone()).await.unwrap();
    mau.stop();
    router.shutdown().await.unwrap();
    r.unwrap();
}

/// A session in Herdr's desktop app, as the phone uses one: started in the app's space, listed
/// under its own holder, a message and its reply, words typed without Enter, then closed (its
/// terminal gone from the core). With `MAU_LIVE_NEW_SPACE=<name>` it starts in a space of its
/// own, made by the app's window under that name (the window must be open), and the space goes
/// with it. Needs the app's core running:
/// `MAU_LIVE_CWD=~/mau-sandbox/run1 cargo test -p mau-host live_herdr_gui -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_herdr_gui() {
    let agent = std::env::var("MAU_LIVE_AGENT").unwrap_or_else(|_| "claude".into());
    let cwd = std::env::var("MAU_LIVE_CWD").expect("MAU_LIVE_CWD");
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let dir = std::env::temp_dir().join("mau-live");
    std::fs::create_dir_all(&dir).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let core = crate::herdr_core::HerdrCore::default();
    assert!(core.running().await, "herdr-core is not running");
    let backends = Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: Some(core.clone()), codex_app: None, external: None };
    let router = crate::start(secret, crate::BindIp::Any, backends, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    // New Session's places: the app's spaces under their holder, which it can start in.
    let places = mau.places().await.unwrap();
    assert!(places.starts.as_ref().is_some_and(|s| s.iter().any(|h| h == "herdr-gui")), "{places:?}");
    assert!(!places.spaces.is_empty() && places.spaces.iter().all(|s| s.holder.as_deref() == Some("herdr-gui")), "{places:?}");
    let new_space = std::env::var("MAU_LIVE_NEW_SPACE").ok();
    let made = |name: &str| {
        let core = core.clone();
        let name = name.to_string();
        async move { core.layout().await.spaces.into_iter().find(|s| s.name == name).map(|s| s.id) }
    };
    if let Some(name) = &new_space {
        assert!(places.makes.as_ref().is_some_and(|m| m.iter().any(|h| h == "herdr-gui")), "{places:?}");
        assert!(made(name).await.is_none(), "a space called {name} is there already");
    }
    let id = mau
        .new_session(agent.clone(), cwd.clone(), None, None, new_space.as_ref().map(|_| "new".into()), None, Some("herdr-gui".into()), new_space.clone())
        .await
        .unwrap();
    assert!(id.starts_with("herdr-gui:t"), "{id}");
    let space = match &new_space {
        Some(name) => made(name).await,
        None => None,
    };
    let address = id.trim_start_matches("herdr-gui:").to_string();
    let view = Arc::new(View::default());
    let _w = mau.watch(id.clone(), 0, None, view.clone());
    let next = "Reply with the single word OK";
    let run = async {
        reached("listed under Herdr GUI", 20, || app.sessions.lock().unwrap().iter().any(|s| s.id == id && s.backend == "herdr-gui" && s.holder_group.is_some())).await?;
        if let Some(name) = &new_space {
            let space = space.clone().ok_or_else(|| format!("no space called {name}"))?;
            let listed = app.sessions.lock().unwrap().iter().find(|s| s.id == id).and_then(|s| s.space.clone());
            if listed.as_deref() != Some(space.as_str()) {
                return Err(format!("the session is in {listed:?}, not in the new space {space}"));
            }
            let folder = mau.places().await.map_err(|e| e.to_string())?.spaces.into_iter().find(|s| s.id == space).and_then(|s| s.folder);
            if folder.as_deref() != Some(cwd.as_str()) {
                return Err(format!("the new space works in {folder:?}"));
            }
        }
        reached("idle", 30, || view.status() == Some(Status::Idle)).await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
        mau.send(id.clone(), next.into(), true, now_ms()).await.map_err(|e| e.to_string())?;
        reached("the message in the chat", 30, || view.has(Role::User, next)).await?;
        reached("the reply", 60, || view.has(Role::Assistant, "OK")).await?;
        reached("idle again", 30, || view.status() == Some(Status::Idle)).await?;
        // Typed and left in the box: capitals and Cyrillic too.
        mau.send(id.clone(), "Draft Черновик".into(), false, now_ms()).await.map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut screen = String::new();
        while !screen.contains("Draft Черновик") {
            if started.elapsed() > Duration::from_secs(5) {
                return Err(format!("the draft is not in the box:\n{screen}"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            screen = core.read(&address, 0).await.map_err(|e| e.to_string())?;
        }
        eprintln!("  ok after {:.1}s: the draft in the box", started.elapsed().as_secs_f64());
        mau.key(id.clone(), "Escape".into()).await.map_err(|e| e.to_string())?;
        Ok(())
    };
    let r = run.await;
    mau.close(id.clone()).await.unwrap();
    let gone = core.call("terminal.get", serde_json::json!({"terminal": address})).await.is_err();
    // The space made for it goes with its only terminal; one left over is closed here.
    let mut left = false;
    if let Some(space) = &space {
        tokio::time::sleep(Duration::from_secs(1)).await;
        left = core.layout().await.spaces.iter().any(|s| s.id == *space);
        if left {
            let _ = core.window(serde_json::json!({"do": "space.close", "args": {"id": space, "confirmed": true}})).await;
        }
    }
    mau.stop();
    router.shutdown().await.unwrap();
    r.unwrap();
    assert!(gone, "its terminal is still in the core");
    assert!(!left, "the space made for it stayed after its terminal closed");
}

/// `until` that says it timed out instead of panicking.
async fn reached(what: &str, secs: u64, mut f: impl FnMut() -> bool) -> Result<(), String> {
    let started = Instant::now();
    while !f() {
        if started.elapsed() > Duration::from_secs(secs) {
            return Err(format!("timed out waiting for: {what}"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("  ok after {:.1}s: {what}", started.elapsed().as_secs_f64());
    Ok(())
}

/// Starts a session through the real Herdr and opens it, as the phone does:
/// `MAU_LIVE_AGENT=omp MAU_LIVE_CWD=/some/dir cargo test -p mau-host live_new_session -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_new_session() {
    let agent = std::env::var("MAU_LIVE_AGENT").unwrap_or_else(|_| "omp".into());
    let cwd = std::env::var("MAU_LIVE_CWD").expect("MAU_LIVE_CWD");
    let prompt = std::env::var("MAU_LIVE_PROMPT").ok();
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let dir = std::env::temp_dir().join("mau-live");
    std::fs::create_dir_all(&dir).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let backends = Backends { tmux: Tmux::default(), herdr: Some(crate::herdr::Herdr::default()), herdr_gui: None, codex_app: None, external: None };
    let router = crate::start(secret, crate::BindIp::Any, backends, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    let started = Instant::now();
    let r = mau.new_session(agent, cwd, prompt, None, None, None, None, None).await;
    eprintln!("new_session in {:.1}s: {r:?}", started.elapsed().as_secs_f64());
    let id = r.unwrap();
    let view = Arc::new(View::default());
    let _w = mau.watch(id.clone(), 0, None, view.clone());
    tokio::time::sleep(Duration::from_secs(8)).await;
    let s = app.sessions.lock().unwrap().iter().find(|s| s.id == id).cloned();
    eprintln!("listed: {s:?}");
    eprintln!("{} chat items, state {:?}", view.chat.lock().unwrap().len(), view.state.lock().unwrap().0);
    mau.stop();
    router.shutdown().await.unwrap();
}

struct Count(Mutex<u64>);
impl mau_core::Progress for Count {
    fn bytes(&self, have: u64) {
        *self.0.lock().unwrap() = have;
    }
}

fn codex_app_replied(app: &crate::codex_app::CodexApp, thread: &str, expected: &str) -> bool {
    app.threads()
        .iter()
        .find(|t| t.id == thread)
        .and_then(|t| t.transcript.as_ref())
        .is_some_and(|path| {
            let mut tail = crate::transcript::Tail::new(
                path.to_path_buf(),
                crate::transcript::Kind::Codex,
                false,
            );
            tail.advance();
            tail.since(0, 0)
                .iter()
                .any(|item| item.role == Role::Assistant && item.text.trim() == expected)
        })
}

/// Real Codex Desktop and its bundled app-server. Creates and archives only a new sandbox thread.
/// `MAU_LIVE_CWD=~/mau-sandbox/codex-app cargo test -p mau-host live_codex_app -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_codex_app() {
    let cwd = std::env::var("MAU_LIVE_CWD").expect("MAU_LIVE_CWD");
    assert!(
        cwd.contains("mau-sandbox"),
        "live writes belong in the sandbox"
    );
    std::fs::create_dir_all(&cwd).unwrap();
    let app = crate::codex_app::CodexApp::start()
        .unwrap()
        .expect("Codex Desktop app-server");
    app.wait_ready(std::time::Duration::from_secs(30))
        .await
        .expect("the bundled app-server is ready");
    let approved_path = std::path::Path::new(&cwd)
        .parent()
        .expect("sandbox parent")
        .join(format!("codex-app-approved-{}", std::process::id()));
    let _ = std::fs::remove_file(&approved_path);
    let mut created = None;
    let run = async {
        let id = app
            .new_session(
                &cwd,
                Some("Reply with exactly: app live one".into()),
                None,
                None,
                None,
            )
            .await?;
        created = Some(id.clone());
        let thread = id.trim_start_matches("codex-app:").to_string();
        until("Codex app first reply", 120, || {
            codex_app_replied(&app, &thread, "app live one")
        })
        .await;
        until("Codex app first turn settled", 15, || {
            app.threads().iter().find(|t| t.id == thread).is_some_and(|t| t.info.status == Status::Idle)
        })
        .await;
        app.send(&thread, &format!("Run exactly this shell command and nothing else: touch {}. Then reply with exactly: approved live", approved_path.display())).await?;
        until("Codex app approval request", 60, || {
            app.threads().iter().find(|t| t.id == thread).is_some_and(|t| t.choices.iter().any(|c| c.label == "Accept"))
        })
        .await;
        let accept = app.threads().into_iter().find(|t| t.id == thread).and_then(|t| t.choices.into_iter().find(|c| c.label == "Accept")).map(|c| c.key).expect("Accept decision");
        app.answer(&thread, &accept, None).await?;
        until("Codex app approved command", 60, || {
            approved_path.exists() && codex_app_replied(&app, &thread, "approved live")
        })
        .await;
        until("Codex app approved turn settled", 15, || {
            app.threads().iter().find(|t| t.id == thread).is_some_and(|t| t.info.status == Status::Idle)
        })
        .await;

        app.send(
            &thread,
            "Run `sleep 15` in the shell, then reply with exactly: app live stopped",
        )
        .await?;
        app.send(&thread, "Also keep this steer in the same turn")
            .await?;
        app.stop(&thread).await?;
        Ok::<String, anyhow::Error>(id)
    }
    .await;
    if let Some(id) = created {
        let _ = app.archive(&id).await;
    }
    let _ = std::fs::remove_file(&approved_path);
    app.shutdown().await;
    run.unwrap();
}

/// The Mac fetches the Whisper model, then the phone's core copies files over the link:
/// `cargo test -p mau-host model_over_link -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn model_over_link() {
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let dir = std::env::temp_dir().join(format!("mau-model-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let router = crate::start(secret, crate::BindIp::Any, Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None }, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    let name = "openai_whisper-large-v3-v20240930_626MB".to_string();
    let started = Instant::now();
    let info = loop {
        let i = mau.model_info(name.clone()).await.unwrap();
        if i.ready {
            break i;
        }
        assert!(i.error.is_none(), "{:?}", i.error);
        eprintln!("  mac: {} / {} MB", i.done / 1_000_000, i.total / 1_000_000);
        assert!(started.elapsed() < Duration::from_secs(1800));
        tokio::time::sleep(Duration::from_secs(10)).await;
    };
    eprintln!("mac has {} files, {} MB, from {}", info.files.len(), info.total / 1_000_000, info.source);
    let f = info.files.iter().find(|f| f.path.ends_with("TextDecoder.mlmodelc/weights/weight.bin")).unwrap();
    let dest = dir.join("weight.bin");
    // Resume: start with the first megabyte already there.
    let src = crate::models::Models::local(&name, &f.path).unwrap();
    std::fs::write(&dest, &std::fs::read(&src).unwrap()[..1_000_000]).unwrap();
    let count = Arc::new(Count(Mutex::new(0)));
    let t = Instant::now();
    let got = mau.fetch_model_file(name.clone(), f.path.clone(), 1_000_000, dest.to_string_lossy().into(), count.clone()).await.unwrap();
    eprintln!("copied {} MB in {:.1}s", got / 1_000_000, t.elapsed().as_secs_f64());
    assert_eq!(got, f.size);
    assert_eq!(std::fs::read(&dest).unwrap(), std::fs::read(&src).unwrap());
    mau.stop();
    router.shutdown().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A relay of our own on this computer (`iroh-relay`, plain http), stopped when dropped.
struct LocalRelay {
    child: std::process::Child,
    url: String,
}

impl LocalRelay {
    /// None without an `iroh-relay` binary (`cargo install iroh-relay --features server`).
    fn start(port: u16, dir: &std::path::Path) -> Option<Self> {
        Self::start_with(port, dir, "")
    }

    /// With `extra` at the end of its config (who gets in, as relay/config.toml says it).
    fn start_with(port: u16, dir: &std::path::Path, extra: &str) -> Option<Self> {
        let bin = std::env::var("HOME").ok().map(|h| std::path::Path::new(&h).join(".cargo/bin/iroh-relay")).filter(|p| p.exists())?;
        let config = dir.join(format!("relay-{port}.toml"));
        std::fs::write(&config, format!("enable_relay = true\nhttp_bind_addr = \"127.0.0.1:{port}\"\nenable_quic_addr_discovery = false\nenable_metrics = false\n{extra}")).unwrap();
        let child = std::process::Command::new(bin).arg("--config-path").arg(&config).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok()?;
        Some(LocalRelay { child, url: format!("http://127.0.0.1:{port}/") })
    }

    fn relay(&self) -> mau_core::Relay {
        mau_core::Relay { url: self.url.clone(), token: None }
    }
}

impl Drop for LocalRelay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A phone moves the host from one relay of our own to another; a second phone, still on the
/// old one, finds it on the new one through its list. Needs `iroh-relay`, not the network.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_moves_the_host_to_another_relay() {
    let dir = std::env::temp_dir().join(format!("mau-relay-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (Some(a), Some(b)) = (LocalRelay::start(33461, &dir), LocalRelay::start(33462, &dir)) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    crate::relay::save(&dir, Some(&a.relay())).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), Some(&a.relay()));
    let host = crate::start(secret, crate::BindIp::Any, Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None }, dir.clone()).await.unwrap();

    // The first phone knows only relay A; the second has B in its list too.
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket.clone(), None, None, None, vec![], app.clone()).unwrap();
    until("online on relay A", 30, || *app.online.lock().unwrap()).await;
    // The pairing secret is good for one phone.
    let id: iroh::EndpointId = host.endpoint().await.id();
    let ticket2 = mau_core::ticket(id, &crate::pairing::Pairing::new(dir.clone()).renew().unwrap(), Some(&a.relay()));
    let other = Arc::new(App::default());
    let second = Mau::new(ticket2, None, None, None, vec![b.relay()], other.clone()).unwrap();
    until("the second phone online on relay A", 30, || *other.online.lock().unwrap()).await;

    // A relay the host cannot reach is refused, and nothing moves.
    let nowhere = mau_core::Relay { url: "http://127.0.0.1:9/".into(), token: None };
    assert!(matches!(mau.move_host(Some(nowhere)).await, Err(mau_core::MauError::Rejected { .. })));
    assert_eq!(crate::relay::load(&dir), Some(a.relay()));

    mau.move_host(Some(b.relay())).await.unwrap();
    assert_eq!(crate::relay::load(&dir), Some(b.relay()));
    assert_eq!(*app.moves.lock().unwrap(), [Some(b.relay())]);
    until("the host on relay B", 10, || host_relay(&host).is_some_and(|u| u == b.url)).await;
    until("back online on relay B", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();
    // The second phone lost it on A and looks on B, the next relay of its list.
    until("the second phone finds it on relay B", 120, || other.moves.lock().unwrap().contains(&Some(b.relay()))).await;
    until("the second phone online on relay B", 30, || *other.online.lock().unwrap()).await;

    mau.stop();
    second.stop();
    host.shutdown().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Our first relay goes away: the host moves to the second on its own, keeping its identity,
/// and the phone finds it there; the first comes back, and so do they. Two local `iroh-relay`s
/// stand for ours (the phone's ticket names the first, its list the second). Needs `iroh-relay`,
/// not the network.
#[tokio::test(flavor = "multi_thread")]
async fn the_host_falls_back_to_our_second_relay_and_returns() {
    let dir = std::env::temp_dir().join(format!("mau-relay-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (Some(a), Some(b)) = (LocalRelay::start(33463, &dir), LocalRelay::start(33464, &dir)) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let timing = crate::relay::Timing { down_for: Duration::from_secs(2), check_back: Duration::from_secs(2), back_after: 1 };
    let ours = crate::relay::Ours::fixed(vec![a.relay(), b.relay()], timing);
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), Some(&a.relay()));
    let backends = Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None };
    let host = crate::start_on(secret.clone(), crate::BindIp::Any, backends, dir.clone(), ours).await.unwrap();

    let app = Arc::new(App::default());
    let mau = Mau::new(ticket, None, None, None, vec![b.relay()], app.clone()).unwrap();
    until("online on the first relay", 30, || *app.online.lock().unwrap()).await;

    // The first goes away: the host moves to the second, and the phone finds it there.
    let (a_url, b_url) = (a.url.clone(), b.url.clone());
    drop(a);
    until("the host on the second relay", 30, || host_relay(&host).is_some_and(|u| u == b_url)).await;
    assert_eq!(host.endpoint().await.id(), secret.public(), "the same identity");
    assert_eq!(crate::relay::load(&dir), None, "not the person's choice: nothing kept");
    until("the phone finds it on the second", 120, || app.moves.lock().unwrap().contains(&Some(b.relay()))).await;
    until("online on the second relay", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();

    // The first is back: so is the host, and the phone follows.
    let a = LocalRelay::start(33463, &dir).unwrap();
    until("the host back on the first relay", 60, || host_relay(&host).is_some_and(|u| u == a_url)).await;
    until("the phone finds it on the first again", 120, || app.moves.lock().unwrap().contains(&Some(a.relay()))).await;
    until("online on the first relay again", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();

    mau.stop();
    host.shutdown().await.unwrap();
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ours are three: the first goes away and the host moves to the second, the second goes away
/// too and it moves to the third, the first comes back and so does the host; then a new list
/// leaves the first out and the host moves to the first of the new one. The phone follows each
/// time through its list. Three local `iroh-relay`s stand for ours. Needs `iroh-relay`, not the
/// network.
#[tokio::test(flavor = "multi_thread")]
async fn the_host_goes_down_our_list_and_back() {
    let dir = std::env::temp_dir().join(format!("mau-relay-list-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (Some(a), Some(b), Some(c)) = (LocalRelay::start(33467, &dir), LocalRelay::start(33468, &dir), LocalRelay::start(33469, &dir)) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let timing = crate::relay::Timing { down_for: Duration::from_secs(2), check_back: Duration::from_secs(2), back_after: 1 };
    let ours = crate::relay::Ours::fixed(vec![a.relay(), b.relay(), c.relay()], timing);
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), Some(&a.relay()));
    let backends = Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None };
    let host = crate::start_on(secret.clone(), crate::BindIp::Any, backends, dir.clone(), ours.clone()).await.unwrap();
    let on = |url: String| move |host: &crate::Host| host_relay(host).is_some_and(|u| u == url);

    let app = Arc::new(App::default());
    let mau = Mau::new(ticket, None, None, None, vec![b.relay(), c.relay()], app.clone()).unwrap();
    until("online on the first relay", 30, || *app.online.lock().unwrap()).await;

    // The first goes away: the second; then the second too: the third.
    let (a_url, b_url, c_url) = (a.url.clone(), b.url.clone(), c.url.clone());
    drop(a);
    let on_b = on(b_url);
    until("the host on the second relay", 30, || on_b(&host)).await;
    until("the phone finds it on the second", 120, || app.moves.lock().unwrap().contains(&Some(b.relay()))).await;
    drop(b);
    let on_c = on(c_url.clone());
    until("the host on the third relay", 60, || on_c(&host)).await;
    assert_eq!(host.endpoint().await.id(), secret.public(), "the same identity");
    assert_eq!(crate::relay::load(&dir), None, "not the person's choice: nothing kept");
    until("the phone finds it on the third", 120, || app.moves.lock().unwrap().contains(&Some(c.relay()))).await;
    until("online on the third relay", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();

    // The first is back: so is the host, and the phone follows.
    let a = LocalRelay::start(33467, &dir).unwrap();
    let on_a = on(a_url);
    until("the host back on the first relay", 60, || on_a(&host)).await;
    until("the phone finds it on the first again", 120, || app.moves.lock().unwrap().last() == Some(&Some(a.relay()))).await;
    until("online on the first relay again", 30, || *app.online.lock().unwrap()).await;

    // A new list without the first: the host leaves it for the first of the new list.
    ours.set(vec![c.relay()]);
    until("the host on the new list's first", 60, || on_c(&host)).await;
    until("the phone finds it there", 120, || app.moves.lock().unwrap().last() == Some(&Some(c.relay()))).await;
    until("online there", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();

    mau.stop();
    host.shutdown().await.unwrap();
    drop((a, c));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Mac moves to another network: the host rebuilds its endpoint on the same relay, bound
/// to the new address, with the same identity, and stays on our first relay; an address gone
/// by the time it binds is looked up again rather than tried for good. Loopback addresses stand
/// for the Wi-Fi's: 127.0.0.1, then one this Mac does not have (192.0.2.1, kept for docs),
/// then all interfaces. It cannot make a socket go dead as a lost Wi-Fi does: the relay's
/// link here outlives the change. Needs `iroh-relay`, not the network.
#[tokio::test(flavor = "multi_thread")]
async fn the_host_rebinds_on_another_network() {
    let dir = std::env::temp_dir().join(format!("mau-rebind-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (Some(a), Some(b)) = (LocalRelay::start(33465, &dir), LocalRelay::start(33466, &dir)) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    // Quick to leave the first: a rebind must not look like the first being out of reach.
    let timing = crate::relay::Timing { down_for: Duration::from_secs(2), check_back: Duration::from_secs(2), back_after: 1 };
    let ours = crate::relay::Ours::fixed(vec![a.relay(), b.relay()], timing);
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), Some(&a.relay()));
    let backends = Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None };
    let address = Arc::new(Mutex::new(Some(std::net::Ipv4Addr::LOCALHOST)));
    let bind = crate::BindIp::Lookup({
        let address = address.clone();
        Arc::new(move || *address.lock().unwrap())
    });
    let host = crate::start_on(secret.clone(), bind, backends, dir.clone(), ours).await.unwrap();
    let bound = |host: &crate::Host| {
        let endpoint = tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(host.endpoint()));
        endpoint.bound_sockets().iter().map(|s| s.ip()).collect::<Vec<_>>()
    };
    assert_eq!(bound(&host), [std::net::Ipv4Addr::LOCALHOST]);

    let app = Arc::new(App::default());
    let mau = Mau::new(ticket, None, None, None, vec![b.relay()], app.clone()).unwrap();
    until("online", 30, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();

    // Another network, whose address is gone again by the time the host binds it; then no
    // physical default route, and the old address gone: all interfaces.
    let gone: std::net::Ipv4Addr = "192.0.2.1".parse().unwrap();
    *address.lock().unwrap() = Some(gone);
    // The Mac still has 127.0.0.1, so the change shows at the next look at the route.
    until("the old endpoint closed", 45, || !*app.online.lock().unwrap()).await;
    *address.lock().unwrap() = None;
    until("bound to all interfaces", 30, || bound(&host).first().is_some_and(|ip| ip.is_unspecified())).await;
    assert_eq!(host.endpoint().await.id(), secret.public(), "the same identity");
    until("online again", 60, || *app.online.lock().unwrap()).await;
    mau.recent().await.unwrap();
    assert_eq!(host_relay(&host).as_deref(), Some(a.url.as_str()), "still on the first relay");
    assert!(app.moves.lock().unwrap().is_empty(), "the phone never had to look elsewhere");

    mau.stop();
    host.shutdown().await.unwrap();
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Live: our second relay lets a Mau client in with the token and turns a wrong one away, and a
/// throwaway host listening there meets a phone that looks for it on ours (the first, then the
/// second). Needs the network and this build's relay token.
/// `cargo test -p mau-host e2e::live_our_second_relay -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn live_our_second_relay() {
    let second = mau_core::our_relays().get(1).cloned().expect("a second relay");
    mau_core::check_relay(&second, mau_core::RELAY_CHECK).await.expect("the second relay lets us in");
    let wrong = mau_core::Relay { url: second.url.clone(), token: Some("not-the-token".into()) };
    assert_eq!(mau_core::reach_relay(&wrong, None, mau_core::RELAY_CHECK).await, mau_core::Reach::Denied);

    let dir = std::env::temp_dir().join(format!("mau-live-second-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    // A host that listens on the second as if the first were out of reach.
    let ours = crate::relay::Ours::fixed(vec![second.clone()], Default::default());
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), None);
    let backends = Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None };
    let host = crate::start_on(secret, crate::BindIp::Any, backends, dir.clone(), ours).await.unwrap();
    let started = Instant::now();
    let app = Arc::new(App::default());
    let mau = Mau::new(ticket, None, None, None, vec![], app.clone()).unwrap();
    until("the phone finds the host on our second relay", 120, || *app.online.lock().unwrap()).await;
    eprintln!("met after {:.1}s", started.elapsed().as_secs_f64());
    assert!(app.moves.lock().unwrap().is_empty(), "ours to the app, wherever");
    mau.recent().await.unwrap();
    mau.stop();
    host.shutdown().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The relay the host's endpoint is on now, if it knows yet.
fn host_relay(host: &crate::Host) -> Option<String> {
    let endpoint = tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(host.endpoint()));
    endpoint.addr().relay_urls().next().map(|u| u.to_string())
}

#[derive(Default)]
struct Waiting(Mutex<Vec<String>>);
impl mau_core::TranscribeListener for Waiting {
    fn preparing(&self, done: u64, total: u64) {
        self.0.lock().unwrap().push(format!("preparing {done}/{total}"));
    }
    fn transcribing(&self) {
        self.0.lock().unwrap().push("transcribing".into());
    }
}

/// A take goes from the phone's core to the host, which reads it with its own Whisper; one
/// the phone gives up on stops. Needs `iroh-relay`, a model file and a folder of its own
/// (the model is linked into its Models):
/// `MAU_CONFIG_DIR=$(mktemp -d) MAU_WHISPER_MODEL=<ggml-large-v3-turbo-q8_0.bin>
/// MAU_WHISPER_CLIP=<16 kHz WAV> cargo test -p mau-host --release transcribe_over_link -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn transcribe_over_link() {
    let dir = crate::paths::config_dir();
    assert!(std::env::var_os("MAU_CONFIG_DIR").is_some(), "set MAU_CONFIG_DIR to a folder of its own");
    let model = std::env::var("MAU_WHISPER_MODEL").expect("MAU_WHISPER_MODEL");
    let clip = std::env::var("MAU_WHISPER_CLIP").expect("MAU_WHISPER_CLIP");
    let name = crate::speech::MODEL;
    let local = crate::models::Models::local(name, &format!("{name}.bin")).unwrap();
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    let _ = std::os::unix::fs::symlink(&model, &local);
    let Some(relay) = LocalRelay::start(33463, &dir) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    crate::relay::save(&dir, Some(&relay.relay())).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(dir.clone()).secret().unwrap(), Some(&relay.relay()));
    let host = crate::start(secret, crate::BindIp::Any, Backends { tmux: Tmux { socket: Some("mau-none".into()) }, herdr: None, herdr_gui: None, codex_app: None, external: None }, dir.clone()).await.unwrap();
    let app = Arc::new(App::default());
    let mau = Arc::new(Mau::new(ticket, None, None, None, vec![], app.clone()).unwrap());
    until("online", 30, || *app.online.lock().unwrap()).await;

    // Given up on while the host checks the model and reads it: nothing breaks.
    let gave_up = tokio::time::timeout(Duration::from_millis(300), mau.transcribe(clip.clone(), vec!["en-US".into()], Arc::new(Waiting::default()), CancelToken::new())).await;
    assert!(gave_up.is_err(), "it was quicker than that: {gave_up:?}");
    // Cancelled as the iPhone does it (its calls are never dropped), once the host reads it:
    // the call ends at once and drops its stream; the host stops the take at its next news.
    let (cancel, waiting) = (CancelToken::new(), Arc::new(Waiting::default()));
    let cancelled = tokio::spawn({
        let (mau, clip, cancel, waiting) = (mau.clone(), clip.clone(), cancel.clone(), waiting.clone());
        async move { mau.transcribe(clip, vec!["en-US".into()], waiting, cancel).await }
    });
    until("the host reads it", 30, || waiting.0.lock().unwrap().iter().any(|w| w == "transcribing")).await;
    let started = Instant::now();
    cancel.cancel();
    match tokio::time::timeout(Duration::from_secs(1), cancelled).await.expect("the call did not end").unwrap() {
        Err(mau_core::MauError::Failed { message }) if message == "cancelled" => eprintln!("cancelled in {:?}", started.elapsed()),
        Ok(_) => eprintln!("read before the cancel: use a longer clip to see it cancelled"),
        r => panic!("{r:?}"),
    }

    for _ in 0..2 {
        let waiting = Arc::new(Waiting::default());
        let started = Instant::now();
        let heard = mau.transcribe(clip.clone(), vec!["ru-RU".into(), "en-US".into()], waiting.clone(), CancelToken::new()).await.unwrap();
        eprintln!("{:.1}s, {:?}: {}", started.elapsed().as_secs_f64(), heard.language, heard.text);
        eprintln!("  heard meanwhile: {:?}", waiting.0.lock().unwrap());
        assert!(!heard.text.is_empty());
        assert!(waiting.0.lock().unwrap().iter().any(|w| w == "transcribing"));
    }
    // Not a WAV: the host says so.
    let junk = dir.join("junk.wav");
    std::fs::write(&junk, b"not audio").unwrap();
    let e = mau.transcribe(junk.to_string_lossy().into(), vec![], Arc::new(Waiting::default()), CancelToken::new()).await.unwrap_err();
    assert!(matches!(&e, mau_core::MauError::Rejected { message } if message.contains("not a WAV")), "{e:?}");
    mau.stop();
    host.shutdown().await.unwrap();
}

/// A process of the test's, stopped when dropped.
struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// One of the owner's commands on the push server's admin socket (push/admin.go), as
/// push/license sends it over ssh.
fn admin(sock: &std::path::Path, path: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(sock).unwrap();
    write!(s, "POST {path} HTTP/1.1\r\nHost: mau-push\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

/// Our relays' license, the way it runs on our servers: an `iroh-relay` with relay/config.toml's
/// access section asks the gate (`mau-push access`), which asks the push server, enforcing. A
/// device past its trial is refused; one the owner grants gets in; a phone its host names (signed
/// with the host's key) joins the grant and gets in, while a stranger naming the host gets
/// nothing; with the push server gone, the gate lets in what the server let in and no one new.
/// Needs `iroh-relay`, Go and openssl, not the network: `cargo test -p mau-host e2e::our_relay`.
#[tokio::test(flavor = "multi_thread")]
async fn our_relay_lets_in_whom_the_server_does() {
    let have = |cmd: &str| std::process::Command::new(cmd).arg("version").output().is_ok();
    if !have("go") || !have("openssl") {
        eprintln!("no go or openssl: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("mau-relay-license-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::create_dir_all(dir.join("gate")).unwrap();
    // The access section exactly as our relays have it, but for the gate's port.
    let config = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../relay/config.toml")).unwrap();
    let access = &config[config.find("[access.http]").expect("relay/config.toml asks the gate")..];
    let (push_port, access_port, gate_port, relay_port) = (33481, 33482, 33483, 33484);
    let Some(relay) = LocalRelay::start_with(relay_port, &dir, &access.replace("127.0.0.1:3352", &format!("127.0.0.1:{gate_port}"))) else {
        eprintln!("no iroh-relay: skipped");
        return;
    };

    // The push server, built from push/, with a made-up APNs key: nothing goes to Apple here.
    let bin = dir.join("mau-push");
    let built = std::process::Command::new("go").args(["build", "-o"]).arg(&bin).arg(".").current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../push")).status().unwrap();
    assert!(built.success(), "go build");
    let key = dir.join("key.p8");
    let made = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out {}", key.display()))
        .status()
        .unwrap();
    assert!(made.success(), "openssl");
    let keys: Vec<iroh::SecretKey> = (0..5).map(|_| iroh::SecretKey::generate()).collect();
    let [host, phone, stranger, newcomer, fresh] = [0, 1, 2, 3, 4].map(|i| keys[i].clone());
    // Host, phone and stranger first connected a month ago: their trials are over.
    let month_ago = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 30 * 86_400;
    let endpoints: serde_json::Map<String, serde_json::Value> =
        [&host, &phone, &stranger].iter().map(|k| (k.public().to_string(), serde_json::json!({ "first": month_ago, "last": month_ago }))).collect();
    std::fs::write(dir.join("state/state.json"), serde_json::json!({ "macs": {}, "channels": {}, "endpoints": endpoints }).to_string()).unwrap();
    let mut push = Child(
        std::process::Command::new(&bin)
            .env_clear()
            .env("MAU_PUSH_TOKEN", "a-token-for-the-test-only")
            .env("MAU_APNS_KEY_ID", "ABCDEFGHIJ")
            .env("MAU_APNS_KEY_FILE", &key)
            .env("MAU_PUSH_STATE", dir.join("state"))
            .env("MAU_RELAY_ENFORCE", "1")
            .env("MAU_PUSH_LISTEN", format!("127.0.0.1:{push_port}"))
            .env("MAU_PUSH_ACCESS_LISTEN", format!("127.0.0.1:{access_port}"))
            .env("MAU_ADMIN_DIR", &dir)
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let _gate = Child(
        std::process::Command::new(&bin)
            .arg("access")
            .env_clear()
            .env("MAU_ACCESS_UPSTREAM", format!("http://127.0.0.1:{access_port}/access"))
            .env("MAU_ACCESS_LISTEN", format!("127.0.0.1:{gate_port}"))
            .env("MAU_ACCESS_STATE", dir.join("gate"))
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let sock = dir.join("admin.sock");
    until("the push server and the gate up", 20, || {
        sock.exists() && std::net::TcpStream::connect(("127.0.0.1", gate_port)).is_ok() && std::net::TcpStream::connect(("127.0.0.1", push_port)).is_ok()
    })
    .await;
    // Signed requests dated the second the server started are refused.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let reach = |k: &iroh::SecretKey| {
        let (relay, k) = (relay.relay(), k.clone());
        async move { mau_core::reach_relay(&relay, Some(k), Duration::from_secs(15)).await }
    };
    use mau_core::Reach;

    // Past their trial, none gets in; a device the relay meets for the first time does.
    assert_eq!(reach(&host).await, Reach::Denied, "the host past its trial");
    assert_eq!(reach(&phone).await, Reach::Denied, "the phone past its trial");
    assert_eq!(reach(&fresh).await, Reach::In, "a new device in its trial");

    // The owner grants the host a license: it gets in.
    let granted = admin(&sock, "/grant", &format!("{{\"id\":\"{}\"}}", host.public()));
    assert!(granted.contains("for good"), "{granted}");
    assert_eq!(reach(&host).await, Reach::In, "the granted host");

    // A stranger naming the host as its own gets nothing.
    let url = format!("http://127.0.0.1:{push_port}/mau-push/v1/license");
    let s = mau_core::license::ask(&url, &stranger, &[host.public().to_string()], &[]).await.unwrap();
    assert!(!s.licensed && s.enforced, "{s:?}");
    assert_eq!(reach(&stranger).await, Reach::Denied, "the stranger who named the host");

    // The host names its phone, signed with its own key: the phone joins the grant.
    let s = mau_core::license::ask(&url, &host, &[], &[phone.public().to_string()]).await.unwrap();
    assert!(s.licensed, "{s:?}");
    assert_eq!(reach(&phone).await, Reach::In, "the phone its licensed host named");

    // The server goes away: the gate lets in what it let in, and no one new.
    drop(push.0.kill());
    let _ = push.0.wait();
    assert_eq!(reach(&phone).await, Reach::In, "a device the server let in, the server away");
    assert_eq!(reach(&newcomer).await, Reach::Denied, "a new device, the server away");
    drop(relay);
    let _ = std::fs::remove_dir_all(&dir);
}

/// How the phone's link holds on a bad network, in numbers: `scripts/weak-link` runs it in a
/// Linux container whose kernel loses packets on the host's way to the relay. Prints one
/// `RESULT` line; it judges nothing itself.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "run by scripts/weak-link"]
async fn weak_link() {
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"));
    let relay = |k: &str| mau_core::Relay { url: env(k), token: None };
    let sh = |cmd: &str| assert!(std::process::Command::new("sh").arg("-c").arg(cmd).status().unwrap().success(), "{cmd}");
    let secs = env("WEAK_SECS").parse::<u64>().unwrap();
    let socket = format!("mau-weak-{}", std::process::id());
    let tmux = Tmux { socket: Some(socket.clone()) };
    let dir = std::env::temp_dir().join(&socket);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: the only test of its process.
    unsafe {
        for (k, v) in [("MAU_CLAUDE_PROJECTS", "projects"), ("MAU_CLAUDE_AGENTS_DIR", "agents"), ("MAU_CLAUDE_STATUS", "status"), ("MAU_CLAUDE_HOOKS", "hooks"), ("MAU_CONFIG_DIR", "config")] {
            std::env::set_var(k, dir.join(v));
        }
        std::env::set_var("MAU_AGENT_COMMAND", fake_agent());
    }
    tmux.new_session("fake", dir.to_str().unwrap(), &fake_agent()).await.unwrap();
    let mut bytes = [0u8; 32];
    crate::getrandom(&mut bytes).unwrap();
    let secret = iroh::SecretKey::from_bytes(&bytes);
    let config = dir.join("config");
    std::fs::create_dir_all(&config).unwrap();
    crate::relay::save(&config, Some(&relay("WEAK_HOST_RELAY"))).unwrap();
    let ticket = mau_core::ticket(secret.public(), &crate::pairing::Pairing::new(config.clone()).secret().unwrap(), Some(&relay("WEAK_PHONE_RELAY")));
    let host = crate::start(secret, crate::BindIp::Any, Backends { tmux: tmux.clone(), herdr: None, herdr_gui: None, codex_app: None, external: None }, config).await.unwrap();
    on_screen("the agent", 20, &tmux, "tmux:fake", "FAKE READY").await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    let link = Arc::new(Link::default());
    let started = Instant::now();
    let mau = Mau::new(ticket, None, None, None, vec![], link.clone()).unwrap();
    until("online", 60, || link.online()).await;
    let first = started.elapsed();
    until("listed", 60, || link.app.sessions.lock().unwrap().iter().any(|s| s.title == "Fake session")).await;
    let id = link.app.sessions.lock().unwrap()[0].id.clone();
    tmux.send_text("fake", &env("WEAK_CHAT"), true).await.unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;

    sh(&env("WEAK_NETWORK"));
    link.start();
    let wakes = std::env::var_os("WEAK_WAKES").is_some();
    let (mut opened, mut sent, mut failed) = (Vec::new(), Vec::new(), 0);
    let (run, mut n) = (Instant::now(), 0);
    while run.elapsed() < Duration::from_secs(secs) {
        n += 1;
        let (view, at) = (Arc::new(View::default()), Instant::now());
        let watcher = mau.watch(id.clone(), 0, None, view.clone());
        // The app comes back from the background as the chat loads (`Connection.wake`).
        if wakes {
            mau.set_network(None);
        }
        while view.chat.lock().unwrap().is_empty() && at.elapsed() < Duration::from_secs(60) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        opened.push(at.elapsed());
        let at = Instant::now();
        match mau.send(id.clone(), format!("note {n}"), true, now_ms()).await {
            Ok(()) => sent.push(at.elapsed()),
            Err(_) => failed += 1,
        }
        watcher.stop();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let (drops, down) = link.so_far();
    // The path dies without a word (another network, a suspended app) and the app wakes.
    let mut direct = 0;
    let (mut noticed, mut back) = (Vec::new(), Vec::new());
    if let Ok(cut) = std::env::var("WEAK_CUT") {
        for _ in 0..env("WEAK_CUTS").parse::<u32>().unwrap() {
            until("online before the cut", 60, || link.online()).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let was = link.ups();
            direct += u32::from(*link.direct.lock().unwrap());
            sh(&cut);
            let at = Instant::now();
            if std::env::var_os("WEAK_QUIET").is_none() {
                mau.set_network(None);
            }
            while link.online() && at.elapsed() < Duration::from_secs(60) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            noticed.push(at.elapsed());
            while link.ups() == was && at.elapsed() < Duration::from_secs(60) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            back.push(at.elapsed());
        }
    }
    let ms = |v: &mut Vec<Duration>| {
        v.sort();
        let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).map_or(0, |d| d.as_millis());
        format!("{}/{}/{}", at(0.5), at(0.9), at(1.0))
    };
    println!(
        "RESULT rounds={n} drops={drops} down_s={:.1} first_ms={} open_ms={} send_ms={} send_failed={failed} cut_direct={direct} noticed_ms={} wake_ms={}",
        down.as_secs_f64(), first.as_millis(), ms(&mut opened), ms(&mut sent), ms(&mut noticed), ms(&mut back)
    );
    mau.stop();
    let _ = tokio::time::timeout(Duration::from_secs(5), host.shutdown()).await;
    tmux.kill_server().await;
}

/// An `App` that also counts how often the link went down, for how long, and came up.
#[derive(Default)]
struct Link {
    app: App,
    direct: Mutex<bool>,
    /// Down since; drops and time down in all; times it came up.
    count: Mutex<(Option<Instant>, u32, Duration, u32)>,
}

impl Link {
    fn online(&self) -> bool {
        *self.app.online.lock().unwrap()
    }
    fn ups(&self) -> u32 {
        self.count.lock().unwrap().3
    }
    fn start(&self) {
        let mut c = self.count.lock().unwrap();
        c.1 = 0;
        c.2 = Duration::ZERO;
    }
    fn so_far(&self) -> (u32, Duration) {
        let c = self.count.lock().unwrap();
        (c.1, c.2 + c.0.map_or(Duration::ZERO, |t| t.elapsed()))
    }
}

impl Listener for Link {
    fn connection(&self, state: ConnState) {
        let (was, is) = (self.online(), matches!(state, ConnState::Online { .. }));
        {
            let c = &mut *self.count.lock().unwrap();
            if was && !is {
                c.0 = Some(Instant::now());
                c.1 += 1;
            } else if is && !was {
                c.2 += c.0.take().map_or(Duration::ZERO, |t| t.elapsed());
                c.3 += 1;
            }
        }
        *self.direct.lock().unwrap() = matches!(state, ConnState::Online { direct: true, .. });
        self.app.connection(state);
    }
    fn sessions(&self, list: Vec<SessionInfo>) {
        self.app.sessions(list);
    }
    fn usage(&self, usage: Vec<mau_core::proto::AgentUsage>) {
        self.app.usage(usage);
    }
    fn relay_moved(&self, relay: Option<mau_core::Relay>) {
        self.app.relay_moved(relay);
    }
}
