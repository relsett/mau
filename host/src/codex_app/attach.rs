//! Catalog, notification and server-request state for Codex Desktop threads.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use mau_core::proto::{
    Choice, FormAnswer, FormOption, FormQuestion, Limit, Meta, QuestionForm, SessionInfo, Status,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::{sync::mpsc, time::Instant};

use super::{
    CodexApp, CodexThread,
    ws::{Event, is_no_active_turn, is_thread_not_found},
};

const CATALOG_PAGE: usize = 50;
/// How many pages the catalog reads at most to find `CATALOG_PAGE` of the app's own threads.
const CATALOG_MAX_PAGES: usize = 4;
/// A Working that no notification ended gives way to an idle catalog after this long.
const STALE_WORKING_MS: i64 = 15_000;

fn catalog_params() -> Value {
    json!({
        "limit": CATALOG_PAGE,
        "sortKey": "updated_at",
        "sortDirection": "desc",
        "sourceKinds": ["vscode"],
        "useStateDbOnly": true,
    })
}
const SEEN_ITEMS: usize = 4096;
const CREATED_SESSIONS: usize = 32;
const CATALOG_GRACE: Duration = Duration::from_secs(120);
const START_READY_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct Shared {
    state: Mutex<State>,
    leases: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    refreshing: AtomicBool,
}

impl Shared {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            leases: Mutex::new(HashMap::new()),
            refreshing: AtomicBool::new(false),
        })
    }
}

#[derive(Default)]
struct State {
    threads: HashMap<String, ThreadData>,
    pending: BTreeMap<(String, String), Pending>,
    replay: HashSet<String>,
    replaying: HashMap<String, u64>,
    // Empty threads may have neither a rollout nor an index entry until the first turn.
    drafts: HashMap<String, Draft>,
    // A resumed thread may be older than every page in the catalog.
    viewing: HashMap<String, Instant>,
    /// Threads Mau subscribed to for a turn of its own: released when that turn completes,
    /// so Codex Desktop can write to them again.
    held: HashSet<String>,
    created_sessions: HashMap<String, CreatedSession>,
    creation_order: VecDeque<String>,
    connected_epoch: Option<u64>,
    limits: Vec<Limit>,
    seen_items: HashSet<(String, String, String)>,
    seen_order: VecDeque<(String, String, String)>,
}

struct Draft {
    until: Instant,
    indexed: bool,
}

#[derive(Clone)]
struct CreatedSession {
    thread_id: String,
    initial_prompt_completed: bool,
}

struct ThreadData {
    info: SessionInfo,
    transcript: Option<PathBuf>,
    model: Option<String>,
    effort: Option<String>,
    next_model: Option<String>,
    next_effort: Option<String>,
    custom_name: Option<String>,
    context_pct: Option<f64>,
    socket_status: Option<Status>,
    approval_waiting: bool,
    turn_id: Option<String>,
    activity: Option<String>,
    working_since: i64,
    seen_ms: Option<i64>,
}

impl ThreadData {
    fn from_catalog(value: &Value) -> Option<(String, Self)> {
        // A terminal's `codex` working through Codex's shared server writes to the same index,
        // marked "vscode" too: its threads belong to its pane in tmux or Herdr.
        if from_terminal(value) {
            return None;
        }
        let id = value.get("id")?.as_str()?.to_string();
        let cwd = value
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // The thread's name, as Codex Desktop shows it (its own or one the user gave);
        // the first message only until Codex has named the thread.
        let title = ["name", "preview"]
            .into_iter()
            .find_map(|key| value.get(key).and_then(Value::as_str).and_then(clean_title))
            .unwrap_or_else(|| folder(&cwd));
        let status_value = value.get("status");
        let catalog_status = catalog_status(status_value).unwrap_or(Status::Unknown);
        let approval_waiting = waiting_on_approval(status_value);
        let activity_ms = value
            .get("updatedAt")
            .and_then(Value::as_i64)
            .map(timestamp_ms)
            .unwrap_or(0);
        let transcript = value
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let info = SessionInfo {
            id: format!("codex-app:{id}"),
            backend: "codex-app".into(),
            agent: "codex".into(),
            title,
            cwd: cwd.clone(),
            status: catalog_status,
            activity_ms,
            has_chat: true,
            last_message_ms: 0,
            last_reply_ms: 0,
            seen_ms: 0,
            group: folder(&cwd),
            space: None,
            space_order: 0,
            instance: Some(id.clone()),
            holder_group: None,
        };
        Some((
            id.clone(),
            Self {
                info,
                transcript,
                model: value
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                effort: value
                    .get("reasoningEffort")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                next_model: None,
                next_effort: None,
                custom_name: None,
                context_pct: None,
                socket_status: None,
                approval_waiting,
                turn_id: None,
                activity: None,
                working_since: 0,
                seen_ms: None,
            },
        ))
    }

    fn placeholder(id: &str) -> Self {
        let info = SessionInfo {
            id: format!("codex-app:{id}"),
            backend: "codex-app".into(),
            agent: "codex".into(),
            title: "Codex thread".into(),
            cwd: String::new(),
            status: Status::Unknown,
            activity_ms: now_ms(),
            has_chat: true,
            last_message_ms: 0,
            last_reply_ms: 0,
            seen_ms: 0,
            group: "Codex".into(),
            space: None,
            space_order: 0,
            instance: Some(id.to_string()),
            holder_group: None,
        };
        Self {
            info,
            transcript: None,
            model: None,
            effort: None,
            next_model: None,
            next_effort: None,
            custom_name: None,
            context_pct: None,
            socket_status: None,
            approval_waiting: false,
            turn_id: None,
            activity: None,
            working_since: 0,
            seen_ms: None,
        }
    }

    /// `held`: Mau is subscribed for a turn of its own, whose notifications are the truth.
    fn merge_catalog(&mut self, fresh: Self, held: bool) {
        self.info.activity_ms = self.info.activity_ms.max(fresh.info.activity_ms);
        // A name set from Mau holds until the catalog has it; then a rename in Desktop wins.
        if self.custom_name.as_ref() == Some(&fresh.info.title) {
            self.custom_name = None;
        }
        self.info.title = fresh.info.title;
        self.info.cwd = fresh.info.cwd;
        self.info.group = fresh.info.group;
        self.info.status = fresh.info.status;
        if self.info.status == Status::Idle && self.socket_status.is_none() {
            self.turn_id = None;
            self.activity = None;
            self.working_since = 0;
        } else if self.info.status == Status::Working
            && self.turn_id.is_some()
            && self.working_since == 0
        {
            self.working_since = now_ms();
        }
        // An index-only refresh may omit the path we learned from thread/read.
        if fresh.transcript.is_some() {
            self.transcript = fresh.transcript;
        }
        self.model = fresh.model;
        self.effort = fresh.effort;
        if self.socket_status.is_none() {
            self.approval_waiting = fresh.approval_waiting;
        }
        // A turn Mau started without staying subscribed sends Mau no `turn/completed`: once
        // the catalog has said idle for a while, Working ends there too.
        if !held
            && self.socket_status == Some(Status::Working)
            && self.info.status == Status::Idle
            && self.working_since > 0
            && now_ms() - self.working_since > STALE_WORKING_MS
        {
            self.socket_status = None;
            self.turn_id = None;
            self.activity = None;
            self.working_since = 0;
        }
    }
}

#[derive(Clone)]
struct Pending {
    epoch: u64,
    id: Value,
    kind: PendingKind,
}

#[derive(Clone)]
enum PendingKind {
    Approval {
        question: String,
        choices: Vec<Choice>,
        decisions: Vec<Value>,
    },
    Form {
        form: QuestionForm,
        questions: Vec<QuestionSpec>,
    },
}

#[derive(Clone)]
struct QuestionSpec {
    id: String,
    is_other: bool,
    multi: bool,
    options: Vec<String>,
}

impl State {
    fn first_turn(&mut self, id: &str) {
        if self.drafts.remove(id).is_some() {
            self.viewing
                .insert(id.to_string(), Instant::now() + CATALOG_GRACE);
        }
    }

    fn needs_replay(&self, id: &str) -> bool {
        // A held thread is already subscribed on this connection.
        !self.held.contains(id)
            && (self.replay.contains(id)
                || self.pending_for(id).is_some()
                || self
                    .threads
                    .get(id)
                    .is_some_and(|thread| thread.approval_waiting))
    }

    fn ensure_thread(&mut self, id: &str) -> &mut ThreadData {
        self.threads
            .entry(id.to_string())
            .or_insert_with(|| ThreadData::placeholder(id))
    }

    fn disconnect(&mut self, epoch: u64) {
        if self.connected_epoch != Some(epoch) {
            return;
        }
        self.connected_epoch = None;
        // The server drops a connection's subscriptions with it.
        self.held.clear();
        // An unpublished draft only existed in the old server's memory.
        for (id, draft) in std::mem::take(&mut self.drafts) {
            if !draft.indexed {
                self.remove_thread(&id);
            }
        }
        self.replay
            .extend(self.pending.keys().map(|(thread, _)| thread.clone()));
        self.pending.clear();
        for thread in self.threads.values_mut() {
            thread.socket_status = None;
            thread.approval_waiting = false;
            thread.activity = None;
            thread.working_since = 0;
        }
    }

    fn remove_thread(&mut self, id: &str) {
        self.threads.remove(id);
        self.viewing.remove(id);
        self.drafts.remove(id);
        self.held.remove(id);
        self.pending.retain(|(thread, _), _| thread != id);
        self.replay.remove(id);
    }

    fn remember_created_session(
        &mut self,
        token: String,
        thread_id: String,
        initial_prompt_completed: bool,
    ) {
        if let Some(created) = self.created_sessions.get_mut(&token) {
            created.thread_id = thread_id;
            created.initial_prompt_completed = initial_prompt_completed;
            return;
        }
        self.creation_order.push_back(token.clone());
        self.created_sessions.insert(
            token,
            CreatedSession {
                thread_id,
                initial_prompt_completed,
            },
        );
        while self.created_sessions.len() > CREATED_SESSIONS {
            if let Some(oldest) = self.creation_order.pop_front() {
                self.created_sessions.remove(&oldest);
            }
        }
    }

    fn complete_created_prompt(&mut self, token: &str, thread_id: &str) {
        if let Some(created) = self.created_sessions.get_mut(token)
            && created.thread_id == thread_id
        {
            created.initial_prompt_completed = true;
        }
    }

    fn upsert_catalog(&mut self, value: &Value) -> Option<String> {
        let (id, fresh) = ThreadData::from_catalog(value)?;
        let held = self.held.contains(&id);
        if let Some(old) = self.threads.get_mut(&id) {
            old.merge_catalog(fresh, held);
        } else {
            self.threads.insert(id.clone(), fresh);
        }
        Some(id)
    }

    fn pending_for<'a>(&'a self, thread_id: &str) -> Option<&'a Pending> {
        self.pending
            .iter()
            .find(|((thread, _), _)| thread == thread_id)
            .map(|(_, pending)| pending)
    }

    fn view(&self, id: &str, data: &ThreadData) -> CodexThread {
        let pending = self.pending_for(id);
        let mut info = data.info.clone();
        if let Some(name) = &data.custom_name {
            info.title.clone_from(name);
        }
        if let Some(seen) = data.seen_ms {
            info.seen_ms = info.seen_ms.max(seen);
        }
        info.status = if pending.is_some() || data.approval_waiting {
            Status::Blocked
        } else {
            data.socket_status.unwrap_or(data.info.status)
        };
        let (question, choices, form) = match pending.map(|p| &p.kind) {
            Some(PendingKind::Approval {
                question, choices, ..
            }) => (Some(question.clone()), choices.clone(), None),
            Some(PendingKind::Form { form, .. }) => (
                form.questions.first().map(|q| q.question.clone()),
                vec![],
                Some(form.clone()),
            ),
            None if data.approval_waiting => (Some("Codex needs approval".into()), vec![], None),
            None => (None, vec![], None),
        };
        CodexThread {
            id: id.to_string(),
            info,
            transcript: data.transcript.clone(),
            question,
            choices,
            form,
            activity: data.activity.clone(),
            working_since: data.working_since,
        }
    }

    fn note_item(&mut self, thread_id: &str, method: &str, item_id: &str) -> bool {
        let key = (
            thread_id.to_string(),
            method.to_string(),
            item_id.to_string(),
        );
        if !self.seen_items.insert(key.clone()) {
            return false;
        }
        self.seen_order.push_back(key);
        if self.seen_order.len() > SEEN_ITEMS
            && let Some(old) = self.seen_order.pop_front()
        {
            self.seen_items.remove(&old);
        }
        true
    }
}

pub(super) async fn run(app: Weak<CodexApp>, mut events: mpsc::UnboundedReceiver<Event>) {
    // The first refresh comes with `Connected`; a tick at once would ask a second time.
    let mut refresh = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(2),
        Duration::from_secs(2),
    );
    refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = refresh.tick() => {
                if let Some(app) = app.upgrade() {
                    app.expire_grace();
                    app.request_refresh();
                } else {
                    return;
                }
            }
            event = events.recv() => {
                let Some(event) = event else { return };
                let Some(app) = app.upgrade() else { return };
                match event {
                    Event::Connected { epoch } => {
                        lock(&app.shared.state).connected_epoch = Some(epoch);
                        app.request_refresh();
                        app.replay_after_reconnect();
                    }
                    Event::Disconnected { epoch } => {
                        lock(&app.shared.state).disconnect(epoch);
                    }
                    Event::Message { epoch, message } => {
                        if lock(&app.shared.state).connected_epoch == Some(epoch) {
                            app.handle_message(epoch, message);
                        }
                    }
                }
            }
        }
    }
}

impl CodexApp {
    fn expire_grace(self: &Arc<Self>) {
        let mut state = lock(&self.shared.state);
        state.viewing.retain(|_, until| *until > Instant::now());
        let expired: Vec<_> = state
            .drafts
            .iter()
            .filter(|(_, draft)| draft.until <= Instant::now())
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            let held = state.held.remove(&id);
            // Without the subscription, an unpublished draft can no longer be trusted.
            // A later catalog entry brings it back if the server persisted it.
            if state.drafts.remove(&id).is_some_and(|draft| !draft.indexed) {
                state.remove_thread(&id);
            }
            if held {
                self.release_later(id);
            }
        }
    }

    fn request_refresh(self: &Arc<Self>) {
        if self.ws.current_epoch().is_none() {
            return;
        }
        let app = Arc::downgrade(self);
        tokio::spawn(async move {
            let Some(app) = app.upgrade() else { return };
            if app.shared.refreshing.swap(true, Ordering::SeqCst) {
                return;
            }
            let result = app.refresh_catalog_pages().await;
            app.shared.refreshing.store(false, Ordering::SeqCst);
            if let Err(e) = result
                && !app.ws.is_stopping()
            {
                // The last complete catalog remains usable. No response payload is logged.
                eprintln!("codex-app: catalog refresh failed: {e:#}");
            }
        });
    }

    fn replay_after_reconnect(self: &Arc<Self>) {
        let threads: Vec<String> = {
            let state = lock(&self.shared.state);
            state.replay.iter().cloned().collect()
        };
        for thread in threads {
            self.request_replay(&thread);
        }
    }

    /// The app's own threads (source `vscode`; CLI sessions belong to tmux and Herdr), the
    /// most recent page, from the server's index: no rollout is scanned, so this stays cheap
    /// at any history size. Live changes in between come from notifications.
    async fn refresh_catalog_pages(&self) -> Result<()> {
        // Threads started in a terminal share the index and are left out (see `from_catalog`):
        // a few more pages keep them from pushing the app's own threads off the list.
        let mut values = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..CATALOG_MAX_PAGES {
            let mut params = catalog_params();
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let page = self.ws.request("thread/list", params).await?;
            let data = page
                .get("data")
                .and_then(Value::as_array)
                .context("thread/list has no data page")?;
            values.extend(data.iter().cloned());
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            let own = values.iter().filter(|v| !from_terminal(v)).count();
            if cursor.is_none() || own >= CATALOG_PAGE {
                break;
            }
        }
        let mut state = lock(&self.shared.state);
        let mut fresh = HashSet::new();
        for value in values {
            if let Some(id) = state.upsert_catalog(&value) {
                fresh.insert(id);
            }
        }
        let mut pending: HashSet<String> = state
            .pending
            .keys()
            .map(|(thread, _)| thread.clone())
            .collect();
        pending.extend(state.replay.iter().cloned());
        pending.extend(state.viewing.keys().cloned());
        for (id, draft) in &mut state.drafts {
            draft.indexed = fresh.contains(id);
            pending.insert(id.clone());
        }
        // A thread Mau holds stays until its turn completes and releases it, even when the
        // index has not listed it yet (just created) or never will (older than the page).
        pending.extend(state.held.iter().cloned());
        state
            .threads
            .retain(|id, _| fresh.contains(id) || pending.contains(id));
        Ok(())
    }

    fn handle_message(self: &Arc<Self>, epoch: u64, message: Value) {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if let Some(id) = message.get("id").filter(|id| !id.is_null()) {
            self.handle_server_request(epoch, id.clone(), method, &params);
            return;
        }
        self.handle_notification(epoch, method, &params);
    }

    /// Approvals and plain question forms become cards on the phone. Everything else (the
    /// app's dynamic tools, secret questions, requests without choices) is left unanswered:
    /// the server sends a request to every subscribed client and takes the first answer, so
    /// an instant error from Mau would win over Codex Desktop, which can answer it.
    fn handle_server_request(&self, epoch: u64, id: Value, method: &str, params: &Value) {
        let approval = matches!(
            method,
            "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/permissions/requestApproval"
        );
        if !approval && method != "item/tool/requestUserInput" {
            return;
        }
        let Some(thread_id) = thread_id(params) else {
            return;
        };
        let kind = if approval {
            approval_kind(method, params, &request_key(&id))
        } else {
            form_kind(params).ok()
        };
        let Some(kind) = kind else {
            return;
        };
        let key = (thread_id.to_string(), request_key(&id));
        let mut state = lock(&self.shared.state);
        let thread = state.ensure_thread(thread_id);
        if approval {
            thread.approval_waiting = true;
        }
        // A resume replays the same request id on a new epoch. Replace its routable socket
        // identity rather than showing a second card or allowing an answer on the old epoch.
        state.pending.insert(key, Pending { epoch, id, kind });
    }

    fn handle_notification(self: &Arc<Self>, _epoch: u64, method: &str, params: &Value) {
        match method {
            "thread/started" => {
                let thread = params.get("thread").unwrap_or(params);
                // Sub-agents, CLI and exec threads start here too; only the app's own count.
                let source = thread.get("source");
                if source.is_none_or(|source| source.as_str() == Some("vscode")) {
                    lock(&self.shared.state).upsert_catalog(thread);
                }
            }
            "thread/status/changed" => {
                let Some(id) = thread_id(params) else { return };
                let status = params
                    .get("status")
                    .or_else(|| params.pointer("/thread/status"));
                let mut state = lock(&self.shared.state);
                let Some(thread) = state.threads.get_mut(id) else {
                    return;
                };
                if let Some(mapped) = status.and_then(|value| catalog_status(Some(value))) {
                    thread.socket_status = Some(mapped);
                }
                if let Some(status) = status {
                    thread.approval_waiting = waiting_on_approval(Some(status));
                }
                thread.info.activity_ms = now_ms();
            }
            "turn/started" => {
                let Some(id) = thread_id(params) else { return };
                let turn = params.get("turn").unwrap_or(params);
                let turn_id = turn
                    .get("id")
                    .or_else(|| turn.get("turnId"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let mut state = lock(&self.shared.state);
                let Some(thread) = state.threads.get_mut(id) else {
                    return;
                };
                thread.turn_id = turn_id.or_else(|| thread.turn_id.clone());
                thread.socket_status = Some(Status::Working);
                thread.approval_waiting = false;
                thread.working_since = now_ms();
                thread.info.activity_ms = now_ms();
                // This may be Desktop's first turn in a thread the phone opened.
                state.first_turn(id);
            }
            "turn/completed" => {
                let Some(id) = thread_id(params) else { return };
                let turn = params.get("turn").unwrap_or(params);
                let completed = turn
                    .get("id")
                    .or_else(|| turn.get("turnId"))
                    .and_then(Value::as_str);
                let mut state = lock(&self.shared.state);
                // A thread outside the catalog shows nothing, but a hold on it still ends.
                let matches_live = match state.threads.get_mut(id) {
                    Some(thread) => {
                        let live = completed.is_none() || thread.turn_id.as_deref() == completed;
                        if live {
                            thread.turn_id = None;
                            thread.socket_status = Some(Status::Idle);
                            thread.approval_waiting = false;
                            thread.activity = None;
                            thread.working_since = 0;
                        }
                        thread.info.activity_ms = now_ms();
                        live
                    }
                    None => true,
                };
                if matches_live && state.held.remove(id) {
                    state.drafts.remove(id);
                    drop(state);
                    self.release_later(id.to_string());
                }
            }
            "item/started"
            | "item/completed"
            | "item/agentMessage/delta"
            | "item/plan/delta"
            | "item/reasoning/delta"
            | "item/reasoning/summaryDelta"
            | "item/fileChange/outputDelta"
            | "item/commandExecution/outputDelta" => {
                let Some(id) = thread_id(params) else { return };
                if let Some(item_id) = item_id(params) {
                    let fresh = lock(&self.shared.state).note_item(id, method, item_id);
                    if !fresh {
                        return;
                    }
                }
                let activity = match method {
                    "item/agentMessage/delta" => Some("Writing a reply".into()),
                    "item/plan/delta" => Some("Updating the plan".into()),
                    "item/reasoning/delta" | "item/reasoning/summaryDelta" => {
                        Some("Reasoning".into())
                    }
                    "item/fileChange/outputDelta" | "item/commandExecution/outputDelta" => {
                        Some("Running tools".into())
                    }
                    "item/started" => Some("Working".into()),
                    _ => None,
                };
                let mut state = lock(&self.shared.state);
                let Some(thread) = state.threads.get_mut(id) else {
                    return;
                };
                if activity.is_some() {
                    thread.activity = activity;
                }
                thread.info.activity_ms = now_ms();
            }
            "thread/readState/changed" => {
                let Some(id) = thread_id(params) else { return };
                let seen = ["seenMs", "lastReadMs", "readAt", "lastReadAt"]
                    .iter()
                    .find_map(|key| params.get(*key).and_then(Value::as_i64))
                    .map(timestamp_ms);
                if let Some(seen) = seen
                    && let Some(thread) = lock(&self.shared.state).threads.get_mut(id)
                {
                    thread.seen_ms = Some(seen);
                }
            }
            "thread/closed" => {
                // Unloaded is not deleted. Let the index catch up, including a new
                // draft whose first write may have to resume it.
                if let Some(id) = thread_id(params) {
                    let mut state = lock(&self.shared.state);
                    if state.drafts.contains_key(id) || state.viewing.contains_key(id) {
                        state.held.remove(id);
                        // No more live notifications. The next catalog refresh is
                        // authoritative, including a new approval in Desktop.
                        if let Some(thread) = state.threads.get_mut(id) {
                            thread.socket_status = None;
                            thread.turn_id = None;
                            thread.activity = None;
                            thread.approval_waiting = false;
                            thread.working_since = 0;
                        }
                    } else {
                        state.remove_thread(id);
                    }
                }
                self.request_refresh();
            }
            "thread/archived" | "thread/deleted" => {
                if let Some(id) = thread_id(params) {
                    lock(&self.shared.state).remove_thread(id);
                }
                self.request_refresh();
            }
            "thread/unarchived" => {
                self.request_refresh();
            }
            "account/rateLimits/updated" => {
                lock(&self.shared.state).limits = parse_limits(params);
            }
            "thread/tokenUsage/updated" => {
                let Some(id) = thread_id(params) else { return };
                if let Some((used, window)) = context_usage(params)
                    && let Some(thread) = lock(&self.shared.state).threads.get_mut(id)
                {
                    thread.context_pct = (window > 0.0).then(|| used * 100.0 / window);
                }
            }
            "mcpServer/startupStatus/updated" | "hook/started" | "hook/completed" => {
                if let Some(id) = thread_id(params) {
                    let mut state = lock(&self.shared.state);
                    let Some(thread) = state.threads.get_mut(id) else {
                        return;
                    };
                    thread.activity = Some(if method == "hook/completed" {
                        "Working".into()
                    } else {
                        "Running tools".into()
                    });
                    thread.info.activity_ms = now_ms();
                }
            }
            "error" => {
                if let Some(id) = thread_id(params) {
                    let mut state = lock(&self.shared.state);
                    let Some(thread) = state.threads.get_mut(id) else {
                        return;
                    };
                    thread.activity = Some("Codex reported an error".into());
                    thread.info.activity_ms = now_ms();
                }
            }
            "serverRequest/resolved" => {
                let Some(id) = thread_id(params) else { return };
                let Some(request_id) = params.get("requestId") else {
                    return;
                };
                let mut state = lock(&self.shared.state);
                state
                    .pending
                    .remove(&(id.to_string(), request_key(request_id)));
                if state.pending_for(id).is_none() {
                    state.replay.remove(id);
                    if let Some(thread) = state.threads.get_mut(id) {
                        thread.approval_waiting = false;
                    }
                }
            }
            // Account and cloud remote-control status are intentionally observational only.
            _ => {}
        }
    }

    pub fn thread(&self, thread_id: &str) -> Option<CodexThread> {
        let id = raw_id(thread_id);
        let state = lock(&self.shared.state);
        Some(state.view(id, state.threads.get(id)?))
    }

    /// Keep a conversation on screen even when it falls off the catalog. No resume
    /// or subscription is needed to continue reading its local transcript.
    pub fn viewing(&self, thread_id: &str) {
        let id = raw_id(thread_id);
        let mut state = lock(&self.shared.state);
        let until = Instant::now() + CATALOG_GRACE;
        if let Some(draft) = state.drafts.get_mut(id)
            && !draft.indexed
        {
            // Don't unload a not-yet-persisted thread during a long first dictation.
            draft.until = until;
        } else if state.threads.contains_key(id) {
            state.viewing.insert(id.to_string(), until);
        }
    }

    /// The index and a live thread can disagree while the rollout is being created.
    /// Ask for metadata without resuming or acquiring a writer lease.
    pub fn request_path(self: &Arc<Self>, thread_id: &str) {
        let id = raw_id(thread_id).to_string();
        let app = self.clone();
        tokio::spawn(async move {
            let Ok(reply) = app.ws.request("thread/read", json!({"threadId":id})).await else {
                return;
            };
            let Some((found, data)) = ThreadData::from_catalog(&reply["thread"]) else {
                return;
            };
            if found == id
                && let Some(thread) = lock(&app.shared.state).threads.get_mut(&id)
                && thread.transcript.is_none()
            {
                thread.transcript = data.transcript;
            }
        });
    }

    pub fn is_new_empty(&self, thread_id: &str) -> bool {
        lock(&self.shared.state)
            .drafts
            .contains_key(raw_id(thread_id))
    }

    pub fn threads(&self) -> Vec<CodexThread> {
        let state = lock(&self.shared.state);
        let mut threads: Vec<_> = state
            .threads
            .iter()
            .map(|(id, data)| state.view(id, data))
            .collect();
        threads.sort_by(|a, b| {
            b.info
                .activity_ms
                .cmp(&a.info.activity_ms)
                .then_with(|| a.info.title.cmp(&b.info.title))
        });
        threads
    }

    /// The chat can stream while questions are recovered. Closing a phone's Watch must
    /// never cancel a resume halfway through, before its matching unsubscribe.
    pub fn request_replay(self: &Arc<Self>, thread_id: &str) {
        let thread_id = raw_id(thread_id);
        let mut state = lock(&self.shared.state);
        let Some(epoch) = state.connected_epoch else {
            return;
        };
        if !state.needs_replay(thread_id) || state.replaying.get(thread_id) == Some(&epoch) {
            return;
        }
        let id = thread_id.to_string();
        state.replaying.insert(id.clone(), epoch);
        let app = self.clone();
        tokio::spawn(async move {
            if app.replay(&id).await.is_err() {
                eprintln!("codex-app: could not recover a pending request");
            }
            let mut state = lock(&app.shared.state);
            if state.replaying.get(&id) == Some(&epoch) {
                state.replaying.remove(&id);
            }
        });
    }

    /// Replays pending approvals/questions with a short writer lease.
    pub async fn replay(&self, thread_id: &str) -> Result<()> {
        let thread_id = raw_id(thread_id);
        let epoch = {
            let state = lock(&self.shared.state);
            if !state.needs_replay(thread_id) {
                return Ok(());
            }
            state.connected_epoch
        };
        let result = self.with_lease(thread_id, false, async { Ok(()) }).await;
        if result.is_ok() {
            let mut state = lock(&self.shared.state);
            if state.connected_epoch == epoch {
                state.replay.remove(thread_id);
            }
        }
        result
    }

    pub async fn send(&self, thread_id: &str, text: &str) -> Result<()> {
        self.send_with_message_id(thread_id, text, None).await
    }

    async fn send_with_message_id(
        &self,
        thread_id: &str,
        text: &str,
        initial_message_id: Option<String>,
    ) -> Result<()> {
        let thread_id = raw_id(thread_id);
        // The Compact button sends Codex's command; the app-server has a request for it, and
        // as text it would only be a message to the model.
        if text.trim() == "/compact" {
            self.request_with_resume_retry(
                thread_id,
                "thread/compact/start",
                json!({"threadId":thread_id}),
            )
            .await?;
            return Ok(());
        }
        match model_command(text) {
            Some(ModelCommand::Model(model)) => {
                lock(&self.shared.state).ensure_thread(thread_id).next_model = Some(model);
                return Ok(());
            }
            Some(ModelCommand::Effort(effort)) => {
                lock(&self.shared.state)
                    .ensure_thread(thread_id)
                    .next_effort = Some(effort);
                return Ok(());
            }
            None => {}
        }
        let (turn_id, model, effort) = {
            let mut state = lock(&self.shared.state);
            if let Some(draft) = state.drafts.get_mut(thread_id) {
                // Don't release the subscription while the first turn is starting.
                draft.until = Instant::now() + CATALOG_GRACE;
            }
            let thread = state.threads.get(thread_id);
            (
                thread.and_then(|t| t.turn_id.clone()),
                thread.and_then(|t| t.next_model.clone()),
                thread.and_then(|t| t.next_effort.clone()),
            )
        };
        let expected_turn = turn_id.clone();
        let mut steering = turn_id.is_some();
        let start_params = || {
            let mut params = json!({"threadId":thread_id, "input":[{"type":"text", "text":text, "text_elements":[]}]});
            if let Some(id) = initial_message_id.as_ref() {
                params["clientUserMessageId"] = json!(id);
            }
            if let Some(model) = model.as_ref() {
                params["model"] = json!(model);
            }
            if let Some(effort) = effort.as_ref() {
                params["effort"] = json!(effort);
            }
            params
        };
        let (method, params) = if let Some(expected) = turn_id {
            (
                "turn/steer",
                json!({
                    "threadId":thread_id,
                    "expectedTurnId":expected,
                    "clientUserMessageId":initial_message_id.clone().unwrap_or_else(client_message_id),
                    "input":[{"type":"text", "text":text, "text_elements":[]}]
                }),
            )
        } else {
            ("turn/start", start_params())
        };
        let first = self
            .request_with_resume_retry(thread_id, method, params)
            .await;
        let result = match first {
            Err(error) if steering && is_no_active_turn(&error) => {
                {
                    let mut state = lock(&self.shared.state);
                    let thread = state.ensure_thread(thread_id);
                    if thread.turn_id == expected_turn {
                        thread.turn_id = None;
                    }
                }
                steering = false;
                self.request_with_resume_retry(thread_id, "turn/start", start_params())
                    .await?
            }
            other => other?,
        };
        if !steering {
            if let Some(turn) = result
                .get("turn")
                .and_then(|turn| turn.get("id"))
                .and_then(Value::as_str)
            {
                let mut state = lock(&self.shared.state);
                state.first_turn(thread_id);
                let thread = state.ensure_thread(thread_id);
                thread.turn_id = Some(turn.to_string());
                thread.socket_status = Some(Status::Working);
                thread.working_since = now_ms();
            }
        }
        Ok(())
    }

    pub async fn stop(&self, thread_id: &str) -> Result<()> {
        let thread_id = raw_id(thread_id);
        let turn_id = lock(&self.shared.state)
            .threads
            .get(thread_id)
            .and_then(|t| t.turn_id.clone());
        let turn_id = match turn_id {
            Some(id) => id,
            None => {
                // A turn started in Desktop before we connected has no turn/started
                // notification. Only interrupt the server's own last, still-live turn.
                let reply = self
                    .ws
                    .request(
                        "thread/read",
                        json!({"threadId":thread_id,"includeTurns":true}),
                    )
                    .await?;
                let thread = &reply["thread"];
                let turn = thread["turns"]
                    .as_array()
                    .and_then(|turns| turns.last())
                    .filter(|turn| thread["id"] == thread_id && turn["status"] == "inProgress")
                    .and_then(|turn| turn["id"].as_str())
                    .filter(|id| !id.is_empty())
                    .context("Codex has no live turn to stop")?;
                let state = lock(&self.shared.state);
                let current = state
                    .threads
                    .get(thread_id)
                    .context("Codex thread closed")?;
                anyhow::ensure!(
                    current.turn_id.as_deref().is_none_or(|id| id == turn),
                    "The Codex turn changed"
                );
                turn.to_string()
            }
        };
        let interrupted = self
            .request_with_resume_retry(
                thread_id,
                "turn/interrupt",
                json!({"threadId":thread_id, "turnId":turn_id}),
            )
            .await;
        if let Err(error) = interrupted {
            if !is_no_active_turn(&error) {
                return Err(error);
            }
            let mut state = lock(&self.shared.state);
            let thread = state.ensure_thread(thread_id);
            if thread.turn_id.as_deref() == Some(turn_id.as_str()) {
                thread.turn_id = None;
                thread.socket_status = Some(Status::Idle);
                thread.activity = None;
                thread.working_since = 0;
            }
        }
        Ok(())
    }

    /// A thread the server has not loaded is resumed for the request. A started turn keeps
    /// that subscription until it completes (its status, approvals and end come to Mau);
    /// anything else releases it at once.
    async fn request_with_resume_retry(
        &self,
        thread_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        match self.ws.request(method, params.clone()).await {
            Err(error) if is_thread_not_found(&error) => {
                let keep = method == "turn/start";
                self.with_lease(thread_id, keep, self.ws.request(method, params))
                    .await
            }
            result => result,
        }
    }

    fn lease(&self, thread_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.shared.leases)
            .entry(thread_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Forgets a thread's lease once nobody else holds or waits for it.
    fn prune_lease(&self, thread_id: &str, lease: &Arc<tokio::sync::Mutex<()>>) {
        let mut leases = lock(&self.shared.leases);
        if Arc::strong_count(lease) <= 2 {
            leases.remove(thread_id);
        }
    }

    /// `keep`: a successful operation leaves the thread subscribed (held) until its turn
    /// completes. It is marked held before the operation, so a turn that completes at once
    /// still finds it and releases it.
    async fn with_lease<T>(
        &self,
        thread_id: &str,
        keep: bool,
        operation: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let lease = self.lease(thread_id);
        let guard = lease.lock().await;
        let resumed = self
            .ws
            .request(
                "thread/resume",
                json!({"threadId":thread_id, "excludeTurns":true}),
            )
            .await;
        if let Err(error) = resumed {
            drop(guard);
            self.prune_lease(thread_id, &lease);
            return Err(error);
        }
        // Held before: a turn of ours still runs on this subscription and releases it itself.
        let was_held = {
            let mut state = lock(&self.shared.state);
            let was_held = state.held.contains(thread_id);
            if keep {
                state.held.insert(thread_id.to_string());
            }
            was_held
        };
        let result = operation.await;
        let held = was_held || (keep && result.is_ok());
        // Release on any failure too, including replayed pending requests.
        let released = if held {
            Ok(Value::Null)
        } else {
            lock(&self.shared.state).held.remove(thread_id);
            self.ws
                .request("thread/unsubscribe", json!({"threadId":thread_id}))
                .await
        };
        drop(guard);
        self.prune_lease(thread_id, &lease);
        match (result, released) {
            (Ok(value), Ok(_)) => Ok(value),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => {
                Err(error.context("could not release the Codex Desktop writer lease"))
            }
        }
    }

    /// A held thread's turn completed: unsubscribe, unless a new turn of ours holds it again.
    fn release_later(self: &Arc<Self>, thread_id: String) {
        let app = Arc::downgrade(self);
        let epoch = self.ws.current_epoch();
        tokio::spawn(async move {
            let Some(app) = app.upgrade() else { return };
            let lease = app.lease(&thread_id);
            let guard = lease.lock().await;
            let release = {
                let mut state = lock(&app.shared.state);
                // A send since the completion started a new turn on this subscription: it
                // holds the thread now, and its own completion releases it.
                let new_turn = state.threads.get(&thread_id).is_some_and(|thread| {
                    thread.turn_id.is_some() && thread.socket_status == Some(Status::Working)
                });
                if new_turn {
                    state.held.insert(thread_id.clone());
                }
                !new_turn && !state.held.contains(&thread_id)
            };
            if release
                && epoch.is_some()
                && app.ws.current_epoch() == epoch
                && app
                    .ws
                    .request("thread/unsubscribe", json!({"threadId":thread_id}))
                    .await
                    .is_err()
            {
                eprintln!("codex-app: could not release a thread subscription");
            }
            drop(guard);
            app.prune_lease(&thread_id, &lease);
        });
    }

    pub async fn answer(&self, thread_id: &str, key: &str, question: Option<&str>) -> Result<()> {
        let thread_id = raw_id(thread_id);
        let (epoch, id, result) = {
            let state = lock(&self.shared.state);
            let pending = state
                .pending
                .iter()
                .filter(|((thread, _), _)| thread == thread_id)
                .filter_map(|(_, pending)| match &pending.kind {
                    PendingKind::Approval { choices, .. }
                        if choices.iter().any(|choice| choice.key == key) =>
                    {
                        Some(pending.clone())
                    }
                    _ => None,
                })
                .next()
                .context("The approval is no longer pending")?;
            let PendingKind::Approval {
                question: current,
                choices,
                decisions,
            } = &pending.kind
            else {
                bail!("The pending request is a question form");
            };
            if let Some(question) = question {
                anyhow::ensure!(
                    crate::push::norm(question) == crate::push::norm(current),
                    "The question has changed"
                );
            }
            let index = choices
                .iter()
                .position(|choice| choice.key == key)
                .context("No such choice")?;
            let decision = decisions.get(index).cloned().context("No such choice")?;
            (pending.epoch, pending.id, json!({"decision":decision}))
        };
        self.ws.respond(epoch, id.clone(), result)?;
        self.finish_pending(thread_id, &request_key(&id), epoch);
        Ok(())
    }

    pub async fn answer_form(&self, thread_id: &str, answers: &[FormAnswer]) -> Result<()> {
        let thread_id = raw_id(thread_id);
        let (epoch, id, result) = {
            let state = lock(&self.shared.state);
            let pending = state
                .pending_for(thread_id)
                .context("The question is no longer pending")?;
            let PendingKind::Form { questions, .. } = &pending.kind else {
                bail!("The pending request is an approval");
            };
            let answers = build_answers(questions, answers)?;
            (
                pending.epoch,
                pending.id.clone(),
                json!({"answers":answers}),
            )
        };
        self.ws.respond(epoch, id.clone(), result)?;
        self.finish_pending(thread_id, &request_key(&id), epoch);
        Ok(())
    }

    fn finish_pending(&self, thread_id: &str, request: &str, epoch: u64) {
        let mut state = lock(&self.shared.state);
        let key = (thread_id.to_string(), request.to_string());
        if state
            .pending
            .get(&key)
            .is_some_and(|pending| pending.epoch == epoch)
        {
            state.pending.remove(&key);
        }
        if state.pending_for(thread_id).is_none() {
            state.replay.remove(thread_id);
            state.ensure_thread(thread_id).approval_waiting = false;
        }
    }

    pub async fn new_session(
        &self,
        cwd: &str,
        prompt: Option<String>,
        model: Option<String>,
        resume: Option<String>,
        token: Option<String>,
    ) -> Result<String> {
        if let Some(model) = model.as_deref() {
            anyhow::ensure!(plain_model(model), "Invalid model name");
        }
        let prompt = prompt.filter(|prompt| !prompt.trim().is_empty());
        let cached = {
            let state = lock(&self.shared.state);
            let cached = token
                .as_ref()
                .and_then(|token| state.created_sessions.get(token));
            if let Some(created) = cached
                && created.initial_prompt_completed
            {
                anyhow::ensure!(
                    state.threads.contains_key(&created.thread_id),
                    super::ws::UNCONFIRMED_START
                );
                return Ok(format!("codex-app:{}", created.thread_id));
            }
            cached.cloned()
        };

        let waiting = Instant::now();
        let ready = self.ws.wait_ready(START_READY_TIMEOUT).await;
        if std::env::var_os("MAU_DEBUG").is_some() {
            eprintln!(
                "codex-app: ready {} ms ok={}",
                waiting.elapsed().as_millis(),
                ready.is_ok()
            );
        }
        let epoch = ready?;
        // A new thread may not be persisted until its first message. Keep the start
        // subscription until that turn completes, or briefly while the user types.
        let mut started = false;
        let id = if let Some(created) = cached.as_ref() {
            created.thread_id.clone()
        } else if let Some(resume) = resume {
            let id = raw_id(&resume).to_string();
            anyhow::ensure!(!id.is_empty(), "Invalid thread id");
            let result = self
                .ws
                .request("thread/read", json!({"threadId":id}))
                .await?;
            let thread = result.get("thread").unwrap_or(&result);
            let mut state = lock(&self.shared.state);
            anyhow::ensure!(
                thread.get("id").and_then(Value::as_str) == Some(id.as_str()),
                "Unexpected Codex thread"
            );
            state
                .upsert_catalog(thread)
                .context("Not a Codex Desktop thread")?;
            state
                .viewing
                .insert(id.clone(), Instant::now() + CATALOG_GRACE);
            id
        } else {
            let mut params = Map::new();
            params.insert("cwd".into(), json!(cwd));
            params.insert("approvalPolicy".into(), json!("on-request"));
            params.insert("sandbox".into(), json!("workspace-write"));
            params.insert("threadSource".into(), json!("mau"));
            if let Some(model) = model.clone() {
                params.insert("model".into(), json!(model));
            }
            let result = self
                .ws
                .request("thread/start", Value::Object(params))
                .await?;
            let thread = result.get("thread").unwrap_or(&result);
            let id = thread
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .context(super::ws::UNCONFIRMED_START)?
                .to_string();
            {
                let mut state = lock(&self.shared.state);
                anyhow::ensure!(
                    self.ws.current_epoch() == Some(epoch),
                    super::ws::UNCONFIRMED_START
                );
                state
                    .upsert_catalog(thread)
                    .context(super::ws::UNCONFIRMED_START)?;
                state.held.insert(id.clone());
                if prompt.is_none() {
                    state.drafts.insert(
                        id.clone(),
                        Draft {
                            until: Instant::now() + CATALOG_GRACE,
                            indexed: false,
                        },
                    );
                }
            }
            started = true;
            id
        };
        if let Some(token) = token.as_ref()
            && cached.is_none()
        {
            lock(&self.shared.state).remember_created_session(
                token.clone(),
                id.clone(),
                prompt.is_none(),
            );
        }
        if let Some(model) = model
            && let Some(thread) = lock(&self.shared.state).threads.get_mut(&id)
        {
            thread.next_model = Some(model);
        }
        if let Some(prompt) = prompt {
            let message_id = token.as_deref().map(stable_client_message_id);
            if let Err(error) = self.send_with_message_id(&id, &prompt, message_id).await {
                if started && lock(&self.shared.state).held.remove(&id) {
                    let _ = self
                        .ws
                        .request("thread/unsubscribe", json!({"threadId":id}))
                        .await;
                }
                return Err(error);
            }
            if let Some(token) = token.as_deref() {
                lock(&self.shared.state).complete_created_prompt(token, &id);
            }
        }
        Ok(format!("codex-app:{id}"))
    }

    pub async fn rename(&self, thread_id: &str, title: &str) -> Result<()> {
        let thread_id = raw_id(thread_id);
        self.ws
            .request(
                "thread/name/set",
                json!({"threadId":thread_id, "name":title}),
            )
            .await?;
        lock(&self.shared.state)
            .ensure_thread(thread_id)
            .custom_name = (!title.is_empty()).then(|| title.to_string());
        Ok(())
    }

    pub async fn archive(&self, thread_id: &str) -> Result<()> {
        let thread_id = raw_id(thread_id);
        self.ws
            .request("thread/archive", json!({"threadId":thread_id}))
            .await?;
        lock(&self.shared.state).remove_thread(thread_id);
        Ok(())
    }

    pub fn meta(&self, thread_id: &str, mut base: Meta) -> Meta {
        let thread_id = raw_id(thread_id);
        let state = lock(&self.shared.state);
        if let Some(thread) = state.threads.get(thread_id) {
            if let Some(model) = thread.next_model.as_ref().or(thread.model.as_ref()) {
                base.model = Some(model.clone());
            }
            if let Some(effort) = thread.next_effort.as_ref().or(thread.effort.as_ref()) {
                base.mode = Some(effort.clone());
            }
            if thread.context_pct.is_some() {
                base.context_pct = thread.context_pct;
            }
        }
        if !state.limits.is_empty() {
            base.limits = state.limits.clone();
        }
        base
    }

    pub fn limits(&self) -> Vec<Limit> {
        lock(&self.shared.state).limits.clone()
    }
}

fn approval_kind(method: &str, params: &Value, request: &str) -> Option<PendingKind> {
    let decisions = params.get("availableDecisions")?.as_array()?.clone();
    if decisions.is_empty() {
        return None;
    }
    let choices = decisions
        .iter()
        .enumerate()
        .map(|(index, decision)| Choice {
            key: format!("{request}:{}", index + 1),
            label: decision_label(decision),
            selected: false,
        })
        .collect();
    let question = params
        .get("reason")
        .and_then(Value::as_str)
        .filter(|r| !r.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match method {
            "item/fileChange/requestApproval" => "Codex asks to change files".into(),
            "item/permissions/requestApproval" => "Codex asks for permissions".into(),
            _ => "Codex asks to run a command".into(),
        });
    Some(PendingKind::Approval {
        question,
        choices,
        decisions,
    })
}

enum FormError {
    Secret,
    Invalid,
}

fn form_kind(params: &Value) -> std::result::Result<PendingKind, FormError> {
    let questions = params
        .get("questions")
        .and_then(Value::as_array)
        .ok_or(FormError::Invalid)?;
    let mut form_questions = Vec::with_capacity(questions.len());
    let mut specs = Vec::with_capacity(questions.len());
    let mut ids = HashSet::new();
    for question in questions {
        if question
            .get("isSecret")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(FormError::Secret);
        }
        let id = question
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or(FormError::Invalid)?
            .to_string();
        if !ids.insert(id.clone()) {
            return Err(FormError::Invalid);
        }
        let text = question
            .get("question")
            .and_then(Value::as_str)
            .ok_or(FormError::Invalid)?
            .to_string();
        let header = question
            .get("header")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let is_other = question
            .get("isOther")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options = question
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut form_options = Vec::with_capacity(options.len());
        let mut labels = Vec::with_capacity(options.len());
        for option in options {
            let label = option
                .get("label")
                .and_then(Value::as_str)
                .ok_or(FormError::Invalid)?
                .to_string();
            let description = option
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            labels.push(label.clone());
            form_options.push(FormOption { label, description });
        }
        let multi = question
            .get("multi")
            .or_else(|| question.get("isMulti"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        form_questions.push(FormQuestion {
            question: text,
            header,
            multi,
            options: form_options,
        });
        specs.push(QuestionSpec {
            id,
            is_other,
            multi,
            options: labels,
        });
    }
    Ok(PendingKind::Form {
        form: QuestionForm {
            questions: form_questions,
            request_id: None,
        },
        questions: specs,
    })
}

fn build_answers(questions: &[QuestionSpec], answers: &[FormAnswer]) -> Result<Map<String, Value>> {
    anyhow::ensure!(answers.len() == questions.len(), "The question has changed");
    let mut out = Map::new();
    for (question, answer) in questions.iter().zip(answers) {
        anyhow::ensure!(
            answer
                .picks
                .iter()
                .all(|pick| *pick > 0 && *pick as usize <= question.options.len()),
            "No such option"
        );
        let mut unique = HashSet::new();
        anyhow::ensure!(
            answer.picks.iter().all(|pick| unique.insert(*pick)),
            "An option was picked twice"
        );
        let text = answer
            .text
            .as_deref()
            .filter(|text| !text.trim().is_empty());
        anyhow::ensure!(
            text.is_none() || question.is_other,
            "This question does not allow other text"
        );
        let mut values: Vec<String> = answer
            .picks
            .iter()
            .map(|pick| question.options[*pick as usize - 1].clone())
            .collect();
        if let Some(text) = text {
            values.push(text.to_string());
        }
        // `QuestionForm` and the desktop protocol use the same multiplicity flag.
        anyhow::ensure!(question.multi || values.len() == 1, "Pick one option");
        anyhow::ensure!(
            !question.multi || !values.is_empty(),
            "Pick at least one option"
        );
        out.insert(question.id.clone(), json!({"answers":values}));
    }
    Ok(out)
}

fn parse_limits(params: &Value) -> Vec<Limit> {
    let limits = params
        .get("rateLimits")
        .or_else(|| params.get("rate_limits"))
        .unwrap_or(params);
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| limits.get(*key).filter(|value| !value.is_null()))
        .filter_map(|window| {
            let used = number(
                window,
                &[
                    "usedPercent",
                    "used_percent",
                    "usedPercentage",
                    "used_percentage",
                ],
            )?;
            let minutes =
                number(window, &["windowMinutes", "window_minutes"]).unwrap_or(0.0) as u64;
            let label = match minutes {
                0 => String::new(),
                minutes if minutes % 1440 == 0 => format!("{}d", minutes / 1440),
                minutes if minutes % 60 == 0 => format!("{}h", minutes / 60),
                minutes => format!("{minutes}m"),
            };
            let resets = number(window, &["resetsAt", "resets_at"]).unwrap_or(0.0) as i64;
            Some(Limit {
                label,
                used_pct: used,
                resets_ms: timestamp_ms(resets),
            })
        })
        .collect()
}

fn context_usage(params: &Value) -> Option<(f64, f64)> {
    let usage = params
        .get("tokenUsage")
        .or_else(|| params.get("usage"))
        .or_else(|| params.get("info"))
        .unwrap_or(params);
    let used = usage
        .pointer("/lastTokenUsage/totalTokens")
        .or_else(|| usage.pointer("/last_token_usage/total_tokens"))
        .or_else(|| usage.get("totalTokens"))
        .or_else(|| usage.get("total_tokens"))
        .and_then(Value::as_f64)?;
    let window = usage
        .get("modelContextWindow")
        .or_else(|| usage.get("model_context_window"))
        .and_then(Value::as_f64)?;
    Some((used, window))
}

fn number(value: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_f64))
}

fn catalog_status(value: Option<&Value>) -> Option<Status> {
    let value = value?;
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())?;
    Some(match kind {
        "active" => Status::Working,
        "idle" => Status::Idle,
        "notLoaded" => Status::Idle,
        _ => Status::Unknown,
    })
}

fn waiting_on_approval(value: Option<&Value>) -> bool {
    value
        .and_then(|status| status.get("activeFlags"))
        .and_then(Value::as_array)
        .is_some_and(|flags| {
            flags
                .iter()
                .any(|flag| flag.as_str() == Some("waitingOnApproval"))
        })
}

fn item_id(params: &Value) -> Option<&str> {
    params
        .get("itemId")
        .and_then(Value::as_str)
        .or_else(|| params.pointer("/item/id").and_then(Value::as_str))
}

fn thread_id(params: &Value) -> Option<&str> {
    params
        .get("threadId")
        .and_then(Value::as_str)
        .or_else(|| params.pointer("/thread/id").and_then(Value::as_str))
        .or_else(|| params.pointer("/turn/threadId").and_then(Value::as_str))
}

fn request_key(id: &Value) -> String {
    id.to_string()
}

fn raw_id(id: &str) -> &str {
    id.strip_prefix("codex-app:").unwrap_or(id)
}

fn clean_title(title: &str) -> Option<String> {
    let title: String = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect();
    (!title.is_empty()).then_some(title)
}

fn folder(cwd: &str) -> String {
    if cwd.is_empty() {
        return "Codex".into();
    }
    Path::new(cwd)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| cwd.to_string())
}

/// A thread the Codex CLI started in a terminal, by the originator Codex records for it.
fn from_terminal(thread: &Value) -> bool {
    thread
        .get("originator")
        .and_then(Value::as_str)
        .is_some_and(|o| {
            matches!(
                o,
                "codex-tui" | "codex_cli_rs" | "codex_exec" | "codex-exec"
            )
        })
}

fn timestamp_ms(timestamp: i64) -> i64 {
    if timestamp != 0 && timestamp.abs() < 1_000_000_000_000 {
        timestamp.saturating_mul(1000)
    } else {
        timestamp
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn decision_label(decision: &Value) -> String {
    if let Some(decision) = decision.as_str() {
        return match decision {
            "accept" => "Accept".into(),
            "acceptForSession" => "Accept for session".into(),
            "decline" => "Decline".into(),
            "cancel" => "Cancel".into(),
            other => other.to_string(),
        };
    }
    match decision
        .as_object()
        .and_then(|object| object.keys().next())
        .map(String::as_str)
    {
        Some("acceptWithExecpolicyAmendment") => "Accept with execpolicy amendment".into(),
        Some("applyNetworkPolicyAmendment") => "Apply network policy amendment".into(),
        Some(other) => other.to_string(),
        None => "Choose".into(),
    }
}

enum ModelCommand {
    Model(String),
    Effort(String),
}

fn model_command(text: &str) -> Option<ModelCommand> {
    if let Some(model) = text.strip_prefix("/model ") {
        if plain_model(model) {
            return Some(ModelCommand::Model(model.to_string()));
        }
        if let Some(effort) = model
            .strip_prefix("--reasoning=")
            .filter(|effort| plain_model(effort))
        {
            return Some(ModelCommand::Effort(effort.to_string()));
        }
    }
    None
}

fn plain_model(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._/~:".contains(c))
}

fn client_message_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let bytes = (time
        ^ ((NEXT.fetch_add(1, Ordering::Relaxed) as u128) << 64)
        ^ (std::process::id() as u128))
        .to_be_bytes();
    format_client_message_id(bytes)
}

fn stable_client_message_id(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    format_client_message_id(bytes)
}

fn format_client_message_id(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio::{net::TcpListener, sync::Notify};
    use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

    type TestSocket = WebSocketStream<tokio::net::TcpStream>;

    fn thread(id: &str) -> Value {
        json!({
            "id":id,
            "preview":"  A   useful\nthread ",
            "cwd":"/Users/me/project",
            "model":"gpt-test",
            "reasoningEffort":"medium",
            "status":{"type":"idle"},
            "path":"/Users/me/.codex/sessions/rollout.jsonl",
            "createdAt":1796150146,
            "updatedAt":1796150152,
            "originator":"codex_desktop",
            "source":"vscode"
        })
    }

    #[test]
    fn threads_from_a_terminal_stay_with_their_pane() {
        let mut tui = thread("t");
        tui["originator"] = json!("codex-tui");
        assert!(ThreadData::from_catalog(&tui).is_none());
        let mut desktop = thread("d");
        desktop["originator"] = json!("Codex Desktop");
        assert!(ThreadData::from_catalog(&desktop).is_some());
        let mut unknown = thread("u");
        unknown["originator"] = Value::Null;
        assert!(
            ThreadData::from_catalog(&unknown).is_some(),
            "an older server says nothing"
        );
    }

    #[test]
    fn title_is_the_name_codex_desktop_shows() {
        let title = |value: Value| ThreadData::from_catalog(&value).unwrap().1.info.title;
        let mut named = thread("t");
        named["name"] = json!(" Fix the  login\nbug ");
        assert_eq!(
            title(named),
            "Fix the login bug",
            "the name, not the first message"
        );
        let mut unnamed = thread("t");
        unnamed["name"] = Value::Null;
        assert_eq!(
            title(unnamed),
            "A useful thread",
            "the first message until Codex names it"
        );
        let mut empty = thread("t");
        empty["name"] = json!("  ");
        empty["preview"] = json!("");
        assert_eq!(title(empty), "project", "then the folder");
    }

    #[test]
    fn a_rename_in_desktop_wins_once_the_catalog_has_mau_s_name() {
        let parse = |name: &str| {
            let mut value = thread("t");
            value["name"] = json!(name);
            ThreadData::from_catalog(&value).unwrap().1
        };
        let mut data = parse("Old");
        data.custom_name = Some("From Mau".into());
        data.merge_catalog(parse("Old"), false);
        assert_eq!(
            data.custom_name.as_deref(),
            Some("From Mau"),
            "the catalog has not caught up yet"
        );
        data.merge_catalog(parse("From Mau"), false);
        assert_eq!(data.custom_name, None);
        data.merge_catalog(parse("From Desktop"), false);
        assert_eq!(data.info.title, "From Desktop");
    }

    fn active_thread(id: &str) -> Value {
        let mut value = thread(id);
        value["status"] = json!({"type":"active"});
        value
    }

    async fn send_json(socket: &mut TestSocket, value: Value) {
        socket
            .send(Message::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    async fn recv_json(socket: &mut TestSocket) -> Value {
        let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let Message::Text(text) = message else {
            panic!("expected a text frame")
        };
        serde_json::from_str(&text).unwrap()
    }

    async fn handshake(socket: &mut TestSocket) {
        let request = recv_json(socket).await;
        assert_eq!(request["method"], "initialize");
        assert_eq!(
            request["params"]["capabilities"],
            json!({
                "experimentalApi":true,
                "requestAttestation":false,
                "requiredHumanApproval":true
            })
        );
        send_json(
            socket,
            json!({
                "jsonrpc":"2.0",
                "id":request["id"],
                "result":{"userAgent":"codex-cli/0.171.0-alpha.13.2", "codexHome":"/tmp/codex"}
            }),
        )
        .await;
    }

    async fn request(socket: &mut TestSocket, method: &str) -> Value {
        let request = recv_json(socket).await;
        assert_eq!(request["method"], method);
        request
    }

    /// The next `method` request; a periodic catalog refresh that comes first (a slow runner)
    /// is answered with `catalog`.
    async fn request_after_refreshes(
        socket: &mut TestSocket,
        method: &str,
        catalog: Value,
    ) -> Value {
        loop {
            let request = recv_json(socket).await;
            if request["method"] == "thread/list" && method != "thread/list" {
                result(socket, &request, catalog.clone()).await;
                continue;
            }
            assert_eq!(request["method"], method);
            return request;
        }
    }

    async fn result(socket: &mut TestSocket, request: &Value, value: Value) {
        send_json(
            socket,
            json!({"jsonrpc":"2.0", "id":request["id"], "result":value}),
        )
        .await;
    }

    async fn wait_for(mut condition: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(4), async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn catalog_approvals_forms_and_unsupported_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let answered = Arc::new(Notify::new());
        let server_answered = answered.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let first = request(&mut socket, "thread/list").await;
            assert_eq!(first["params"], catalog_params());
            assert_eq!(first["params"]["sourceKinds"], json!(["vscode"]));
            assert_eq!(first["params"]["useStateDbOnly"], true);
            // Short of the app's own threads (a terminal's one does not count): the next page is
            // read too, and no further than its end.
            let mut tui = thread("tui");
            tui["originator"] = json!("codex-tui");
            result(
                &mut socket,
                &first,
                json!({"data":[thread("t"), tui], "nextCursor":"page-2"}),
            )
            .await;
            let second = request(&mut socket, "thread/list").await;
            assert_eq!(second["params"]["cursor"], "page-2");
            result(&mut socket, &second, json!({"data":[], "nextCursor":null})).await;

            let amendment =
                json!({"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["touch","x"]}});
            let approval = json!({
                "jsonrpc":"2.0", "id":41, "method":"item/commandExecution/requestApproval",
                "params":{"threadId":"t", "turnId":"turn-1", "itemId":"exec-1", "reason":"Allow this?",
                          "availableDecisions":["accept", amendment, "cancel"]}
            });
            send_json(&mut socket, approval.clone()).await;
            send_json(&mut socket, approval).await;
            let answered = recv_json(&mut socket).await;
            assert_eq!(answered["id"], 41);
            assert_eq!(answered["result"]["decision"], amendment);

            send_json(&mut socket, json!({
                "jsonrpc":"2.0", "id":42, "method":"item/tool/requestUserInput",
                "params":{"threadId":"t", "turnId":"turn-1", "itemId":"call-1", "questions":[{
                    "id":"colour", "header":"Colour", "question":"Which colour?", "isOther":true,
                    "isSecret":false, "options":[{"label":"Blue", "description":"Sky"}]
                }]}
            }))
            .await;
            let form = recv_json(&mut socket).await;
            assert_eq!(form["id"], 42);
            assert_eq!(
                form["result"]["answers"],
                json!({"colour":{"answers":["Violet"]}})
            );

            // Left to Codex Desktop: the app's own tools and a secret question.
            send_json(&mut socket, json!({"jsonrpc":"2.0", "id":43, "method":"item/tool/call", "params":{"threadId":"t"}})).await;
            send_json(
                &mut socket,
                json!({
                    "jsonrpc":"2.0", "id":44, "method":"item/tool/requestUserInput",
                    "params":{"threadId":"t", "questions":[{"id":"password", "question":"Password?",
                              "isOther":true, "isSecret":true, "options":[]}]}
                }),
            )
            .await;
            let quiet = tokio::time::Instant::now() + Duration::from_millis(500);
            while let Ok(Some(Ok(Message::Text(text)))) =
                tokio::time::timeout_at(quiet, socket.next()).await
            {
                let frame: Value = serde_json::from_str(&text).unwrap();
                assert!(
                    frame.get("method").is_some(),
                    "Mau answered a request it cannot handle: {frame}"
                );
            }
            server_answered.notify_one();
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| app.threads().len() == 1).await;
        let mapped = app.threads().remove(0);
        assert_eq!(mapped.info.id, "codex-app:t");
        assert_eq!(mapped.info.backend, "codex-app");
        assert_eq!(mapped.info.agent, "codex");
        assert_eq!(mapped.info.title, "A useful thread");
        assert_eq!(mapped.info.group, "project");
        assert_eq!(mapped.info.instance.as_deref(), Some("t"));
        assert_eq!(mapped.info.holder_group, None);
        assert!(mapped.info.has_chat);
        assert_eq!(
            mapped.transcript,
            Some(PathBuf::from("/Users/me/.codex/sessions/rollout.jsonl"))
        );
        assert_eq!(
            app.meta("t", Meta::default()).model.as_deref(),
            Some("gpt-test")
        );

        wait_for(|| {
            app.threads()
                .first()
                .is_some_and(|thread| thread.info.status == Status::Blocked)
        })
        .await;
        assert_eq!(
            lock(&app.shared.state).pending.len(),
            1,
            "the replayed request was deduplicated"
        );
        let blocked = app.threads().remove(0);
        assert_eq!(blocked.choices.len(), 3);
        assert_eq!(blocked.choices[1].label, "Accept with execpolicy amendment");
        let answer_key = blocked.choices[1].key.clone();
        assert!(app.answer("t", "2", Some("Allow this?")).await.is_err());
        app.answer("t", &answer_key, Some("Allow this?"))
            .await
            .unwrap();
        wait_for(|| lock(&app.shared.state).pending.is_empty()).await;

        wait_for(|| {
            app.threads()
                .first()
                .is_some_and(|thread| thread.form.is_some())
        })
        .await;
        app.answer_form(
            "t",
            &[FormAnswer {
                picks: vec![],
                text: Some("Violet".into()),
            }],
        )
        .await
        .unwrap();
        wait_for(|| lock(&app.shared.state).pending.is_empty()).await;
        tokio::time::timeout(Duration::from_secs(3), answered.notified())
            .await
            .unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_resumed_turn_holds_the_thread_until_it_completes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let complete = Arc::new(Notify::new());
        let server_complete = complete.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(
                &mut socket,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;

            let first = request(&mut socket, "turn/start").await;
            assert_eq!(first["params"]["model"], "gpt-next");
            assert_eq!(first["params"]["effort"], "high");
            send_json(&mut socket, json!({"jsonrpc":"2.0", "id":first["id"], "error":{"code":-32600, "message":"thread not found"}})).await;
            let resume = request(&mut socket, "thread/resume").await;
            assert_eq!(
                resume["params"],
                json!({"threadId":"t", "excludeTurns":true})
            );
            result(&mut socket, &resume, json!({})).await;
            let retried = request(&mut socket, "turn/start").await;
            assert_eq!(retried["params"]["input"][0]["text"], "hello");
            result(
                &mut socket,
                &retried,
                json!({"turn":{"id":"turn-live", "status":"inProgress"}}),
            )
            .await;

            // Held for the turn: no unsubscribe until it completes.
            let steer = request(&mut socket, "turn/steer").await;
            assert_eq!(steer["params"]["expectedTurnId"], "turn-live");
            assert!(
                !steer["params"]["clientUserMessageId"]
                    .as_str()
                    .unwrap()
                    .is_empty()
            );
            send_json(&mut socket, json!({"jsonrpc":"2.0", "id":steer["id"], "error":{"code":-32600, "message":"no active turn to steer"}})).await;
            let restarted = request(&mut socket, "turn/start").await;
            assert_eq!(restarted["params"]["input"][0]["text"], "also this");
            result(
                &mut socket,
                &restarted,
                json!({"turn":{"id":"turn-next", "status":"inProgress"}}),
            )
            .await;
            let interrupt = request(&mut socket, "turn/interrupt").await;
            assert_eq!(interrupt["params"]["turnId"], "turn-next");
            result(&mut socket, &interrupt, json!({})).await;
            server_complete.notified().await;
            send_json(
                &mut socket,
                json!({
                    "jsonrpc":"2.0", "method":"turn/completed",
                    "params":{"threadId":"t", "turn":{"id":"turn-next", "status":"completed"}}
                }),
            )
            .await;
            let unsubscribe = request(&mut socket, "thread/unsubscribe").await;
            assert_eq!(unsubscribe["params"]["threadId"], "t");
            result(&mut socket, &unsubscribe, json!({})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| app.threads().len() == 1).await;
        app.send("t", "/model gpt-next").await.unwrap();
        app.send("t", "/model --reasoning=high").await.unwrap();
        app.send("t", "hello").await.unwrap();
        assert_eq!(
            lock(&app.shared.state).threads["t"].turn_id.as_deref(),
            Some("turn-live")
        );
        assert!(lock(&app.shared.state).held.contains("t"));
        app.send("t", "also this").await.unwrap();
        assert_eq!(
            lock(&app.shared.state).threads["t"].turn_id.as_deref(),
            Some("turn-next")
        );
        app.stop("t").await.unwrap();
        assert_eq!(
            lock(&app.shared.state).threads["t"].turn_id.as_deref(),
            Some("turn-next")
        );
        complete.notify_one();
        wait_for(|| lock(&app.shared.state).threads["t"].turn_id.is_none()).await;
        assert!(!lock(&app.shared.state).held.contains("t"));
        // No pending request means replay cannot take a lease or emit any socket request.
        app.replay("t").await.unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn reconnect_keeps_active_turn_candidate_for_steer_and_stop() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let listed = Arc::new(Notify::new());
        let server_listed = listed.clone();
        let server =
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut first = accept_async(stream).await.unwrap();
                handshake(&mut first).await;
                let list = request(&mut first, "thread/list").await;
                result(
                    &mut first,
                    &list,
                    json!({"data":[active_thread("t")], "nextCursor":null}),
                )
                .await;
                send_json(&mut first, json!({
                "jsonrpc":"2.0", "method":"turn/started",
                "params":{"threadId":"t", "turn":{"id":"turn-active", "status":"inProgress"}}
            })).await;
                tokio::time::sleep(Duration::from_millis(75)).await;
                drop(first);

                let (stream, _) = listener.accept().await.unwrap();
                let mut second = accept_async(stream).await.unwrap();
                handshake(&mut second).await;
                let list = request(&mut second, "thread/list").await;
                result(
                    &mut second,
                    &list,
                    json!({"data":[active_thread("t")], "nextCursor":null}),
                )
                .await;
                server_listed.notify_one();
                let steer = request(&mut second, "turn/steer").await;
                assert_eq!(steer["params"]["expectedTurnId"], "turn-active");
                result(&mut second, &steer, json!({})).await;
                let interrupt = request(&mut second, "turn/interrupt").await;
                assert_eq!(interrupt["params"]["turnId"], "turn-active");
                result(&mut second, &interrupt, json!({})).await;
            });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| {
            lock(&app.shared.state)
                .threads
                .get("t")
                .is_some_and(|thread| thread.turn_id.as_deref() == Some("turn-active"))
        })
        .await;
        tokio::time::timeout(Duration::from_secs(4), listed.notified())
            .await
            .unwrap();
        app.send("t", "continue").await.unwrap();
        app.stop("t").await.unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn stop_accepts_that_the_turn_already_finished() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(
                &mut socket,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;
            let interrupt = request(&mut socket, "turn/interrupt").await;
            assert_eq!(interrupt["params"]["turnId"], "turn-gone");
            send_json(&mut socket, json!({"jsonrpc":"2.0", "id":interrupt["id"], "error":{"code":-32600, "message":"no active turn to interrupt"}})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| app.threads().len() == 1).await;
        lock(&app.shared.state).ensure_thread("t").turn_id = Some("turn-gone".into());
        app.stop("t").await.unwrap();
        let state = lock(&app.shared.state);
        assert_eq!(state.threads["t"].turn_id, None);
        assert_eq!(
            state.view("t", &state.threads["t"]).info.status,
            Status::Idle
        );
        drop(state);
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn reconnect_replays_pending_once_and_resolution_clears_it() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let released = Arc::new(Notify::new());
        let server_released = released.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut first = accept_async(stream).await.unwrap();
            handshake(&mut first).await;
            let list = request(&mut first, "thread/list").await;
            result(
                &mut first,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;
            let approval = json!({
                "jsonrpc":"2.0", "id":"req", "method":"item/fileChange/requestApproval",
                "params":{"threadId":"t", "reason":"Apply?", "availableDecisions":["accept", "decline"]}
            });
            send_json(&mut first, approval.clone()).await;
            send_json(&mut first, approval.clone()).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(first);

            let (stream, _) = listener.accept().await.unwrap();
            let mut second = accept_async(stream).await.unwrap();
            handshake(&mut second).await;
            loop {
                let frame = recv_json(&mut second).await;
                match frame["method"].as_str() {
                    Some("thread/list") => {
                        result(
                            &mut second,
                            &frame,
                            json!({"data":[thread("t")], "nextCursor":null}),
                        )
                        .await
                    }
                    Some("thread/resume") => {
                        send_json(&mut second, approval.clone()).await;
                        result(&mut second, &frame, json!({})).await;
                    }
                    Some("thread/unsubscribe") => {
                        result(&mut second, &frame, json!({})).await;
                        server_released.notify_one();
                    }
                    Some(method) => panic!("unexpected request {method}"),
                    None if frame["id"] == "req" => {
                        assert_eq!(frame["result"]["decision"], "accept");
                        send_json(&mut second, json!({
                            "jsonrpc":"2.0", "id":"other", "method":"item/permissions/requestApproval",
                            "params":{"threadId":"t", "availableDecisions":["accept", "cancel"]}
                        }))
                        .await;
                        tokio::time::sleep(Duration::from_millis(75)).await;
                        send_json(
                            &mut second,
                            json!({
                                "jsonrpc":"2.0", "method":"serverRequest/resolved",
                                "params":{"threadId":"t", "requestId":"other"}
                            }),
                        )
                        .await;
                        break;
                    }
                    None => panic!("unexpected response"),
                }
            }
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| lock(&app.shared.state).pending_for("t").is_some()).await;
        assert_eq!(lock(&app.shared.state).pending.len(), 1);
        wait_for(|| {
            lock(&app.shared.state)
                .pending_for("t")
                .is_some_and(|pending| pending.epoch == 2)
        })
        .await;
        assert_eq!(
            lock(&app.shared.state).pending.len(),
            1,
            "reconnect replaced rather than duplicated the request"
        );
        tokio::time::timeout(Duration::from_secs(3), released.notified())
            .await
            .unwrap();
        let answer_key = app.threads().remove(0).choices[0].key.clone();
        app.answer("t", &answer_key, Some("Apply?")).await.unwrap();
        wait_for(|| {
            lock(&app.shared.state)
                .pending_for("t")
                .is_some_and(|pending| pending.id == "other")
        })
        .await;
        wait_for(|| lock(&app.shared.state).pending_for("t").is_none()).await;
        assert!(!lock(&app.shared.state).threads["t"].approval_waiting);
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn leases_serialize_resume_retry_and_unsubscribe_per_thread() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let first_retry = Arc::new(Notify::new());
        let release_first = Arc::new(Notify::new());
        let server_first_retry = first_retry.clone();
        let server_release_first = release_first.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(
                &mut socket,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;

            let resume = request(&mut socket, "thread/resume").await;
            result(&mut socket, &resume, json!({})).await;
            let retry = request(&mut socket, "turn/start").await;
            assert_eq!(retry["params"]["input"][0]["text"], "first");
            server_first_retry.notify_one();
            server_release_first.notified().await;
            result(&mut socket, &retry, json!({})).await;
            let unsubscribe = request(&mut socket, "thread/unsubscribe").await;
            result(&mut socket, &unsubscribe, json!({})).await;

            // The second resume must not pass the first operation's unsubscribe.
            let resume = request(&mut socket, "thread/resume").await;
            result(&mut socket, &resume, json!({})).await;
            let retry = request(&mut socket, "turn/start").await;
            assert_eq!(retry["params"]["input"][0]["text"], "second");
            result(&mut socket, &retry, json!({})).await;
            let unsubscribe = request(&mut socket, "thread/unsubscribe").await;
            result(&mut socket, &unsubscribe, json!({})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| app.threads().len() == 1).await;
        let first_app = app.clone();
        let first = tokio::spawn(async move {
            first_app
                .with_lease(
                    "t",
                    false,
                    first_app.ws.request(
                        "turn/start",
                        json!({"threadId":"t", "input":[{"type":"text", "text":"first"}]}),
                    ),
                )
                .await
        });
        first_retry.notified().await;
        let second_app = app.clone();
        let second = tokio::spawn(async move {
            second_app
                .with_lease(
                    "t",
                    false,
                    second_app.ws.request(
                        "turn/start",
                        json!({"threadId":"t", "input":[{"type":"text", "text":"second"}]}),
                    ),
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        release_first.notify_one();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn new_session_token_reuses_thread_and_stable_prompt_id() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let catalog_ready = Arc::new(Notify::new());
        let server_catalog_ready = catalog_ready.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(&mut socket, &list, json!({"data":[], "nextCursor":null})).await;
            server_catalog_ready.notify_one();
            let start = request(&mut socket, "thread/start").await;
            result(&mut socket, &start, json!({"thread":thread("created")})).await;
            let first = request(&mut socket, "turn/start").await;
            assert_eq!(
                first["params"]["clientUserMessageId"],
                stable_client_message_id("new-session-token")
            );
            send_json(
                &mut socket,
                json!({"jsonrpc":"2.0", "id":first["id"], "error":{"code":-32600, "message":"initial turn response lost"}}),
            )
            .await;
            let released = request(&mut socket, "thread/unsubscribe").await;
            assert_eq!(released["params"]["threadId"], "created");
            result(&mut socket, &released, json!({})).await;
            let retry = request(&mut socket, "turn/start").await;
            assert_eq!(retry["params"], first["params"]);
            result(&mut socket, &retry, json!({"turn":{"id":"turn-created"}})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        app.ws.wait_ready(Duration::from_secs(2)).await.unwrap();
        catalog_ready.notified().await;
        let token = Some("new-session-token".to_string());
        let error = app
            .new_session(
                "/Users/me/project",
                Some("initial prompt".into()),
                None,
                None,
                token.clone(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("initial turn response lost"));
        assert!(
            !lock(&app.shared.state).created_sessions["new-session-token"].initial_prompt_completed
        );
        let id = app
            .new_session(
                "/Users/me/project",
                Some("initial prompt".into()),
                None,
                None,
                token.clone(),
            )
            .await
            .unwrap();
        assert_eq!(id, "codex-app:created");
        assert!(
            lock(&app.shared.state).created_sessions["new-session-token"].initial_prompt_completed
        );
        let completed = app
            .new_session(
                "/Users/me/project",
                Some("initial prompt".into()),
                None,
                None,
                token,
            )
            .await
            .unwrap();
        assert_eq!(completed, id);
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_held_thread_survives_the_catalog_and_replay_until_its_turn_ends() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked = Arc::new(Notify::new());
        let server_asked = asked.clone();
        let replayed = Arc::new(Notify::new());
        let server_replayed = replayed.clone();
        let listed = Arc::new(Notify::new());
        let server_listed = listed.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(&mut socket, &list, json!({"data":[], "nextCursor":null})).await;
            server_listed.notify_one();
            let start = request_after_refreshes(
                &mut socket,
                "thread/start",
                json!({"data":[], "nextCursor":null}),
            )
            .await;
            result(&mut socket, &start, json!({"thread":thread("new")})).await;
            let turn = request_after_refreshes(
                &mut socket,
                "turn/start",
                json!({"data":[], "nextCursor":null}),
            )
            .await;
            result(&mut socket, &turn, json!({"turn":{"id":"turn-1"}})).await;
            send_json(&mut socket, json!({
                "jsonrpc":"2.0", "id":"ask", "method":"item/fileChange/requestApproval",
                "params":{"threadId":"new", "reason":"Apply?", "availableDecisions":["accept", "decline"]}
            }))
            .await;
            server_asked.notify_one();
            server_replayed.notified().await;
            // The index has not listed the new thread yet: the next refresh misses it.
            let list = request_after_refreshes(
                &mut socket,
                "thread/list",
                json!({"data":[], "nextCursor":null}),
            )
            .await;
            result(&mut socket, &list, json!({"data":[], "nextCursor":null})).await;
            send_json(
                &mut socket,
                json!({
                    "jsonrpc":"2.0", "method":"turn/completed",
                    "params":{"threadId":"new", "turn":{"id":"turn-1", "status":"completed"}}
                }),
            )
            .await;
            // The first request after the turn is the release: replay sent nothing.
            let released = request_after_refreshes(
                &mut socket,
                "thread/unsubscribe",
                json!({"data":[], "nextCursor":null}),
            )
            .await;
            assert_eq!(released["params"]["threadId"], "new");
            result(&mut socket, &released, json!({})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        app.ws.wait_ready(Duration::from_secs(2)).await.unwrap();
        // The catalog request goes first on connect; the test server answers in that order.
        tokio::time::timeout(Duration::from_secs(3), listed.notified())
            .await
            .unwrap();
        app.new_session("/Users/me/project", Some("go".into()), None, None, None)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), asked.notified())
            .await
            .unwrap();
        wait_for(|| lock(&app.shared.state).pending_for("new").is_some()).await;
        app.replay("new").await.unwrap();
        assert!(lock(&app.shared.state).held.contains("new"));
        replayed.notify_one();
        wait_for(|| lock(&app.shared.state).held.is_empty()).await;
        assert!(
            app.threads().iter().any(|t| t.id == "new"),
            "kept until its own turn ended"
        );
        app.shutdown().await;
        server.await.unwrap();
    }

    #[tokio::test]
    async fn compact_is_a_request_not_a_message() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let catalog = json!({"data":[thread("t")], "nextCursor":null});
            let list = request(&mut socket, "thread/list").await;
            result(&mut socket, &list, catalog.clone()).await;
            let compact =
                request_after_refreshes(&mut socket, "thread/compact/start", catalog).await;
            assert_eq!(compact["params"], json!({"threadId":"t"}));
            result(&mut socket, &compact, json!({})).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| app.threads().len() == 1).await;
        app.send("codex-app:t", " /compact ").await.unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    async fn fake_app() -> (Arc<CodexApp>, TestSocket) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app = CodexApp::start_test(format!("ws://{}", listener.local_addr().unwrap()));
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        handshake(&mut socket).await;
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[]})).await;
        wait_for(|| !app.shared.refreshing.load(Ordering::SeqCst)).await;
        (app, socket)
    }

    async fn draft(app: &Arc<CodexApp>, socket: &mut TestSocket) -> String {
        let start = app.new_session("/fake", None, None, None, Some("token".into()));
        let reply = async {
            let req = request_after_refreshes(socket, "thread/start", json!({"data":[]})).await;
            result(socket, &req, json!({"thread":{"id":"new","cwd":"/fake"}})).await;
        };
        let (id, ()) = tokio::join!(start, reply);
        let id = id.unwrap();
        assert_eq!(id, "codex-app:new");
        assert!(app.is_new_empty(&id));
        assert!(app.thread(&id).is_some());
        id
    }

    #[tokio::test]
    async fn draft_survives_stale_catalog_and_is_released_after_desktop_turn() {
        let (app, mut socket) = fake_app().await;
        let id = draft(&app, &mut socket).await;
        // The Watch and Send handlers both look up the session before a scan.
        let registry = crate::sessions::Registry::new(crate::sessions::Backends {
            tmux: crate::tmux::Tmux {
                socket: Some("unused".into()),
            },
            herdr: None,
            herdr_gui: None,
            codex_app: Some(app.clone()),
        });
        assert!(registry.list.borrow().is_empty());
        let session = registry.get(&id).unwrap();
        assert_eq!(session.backend, crate::sessions::Backend::CodexApp);
        assert_eq!(session.pane, "new");
        assert!(!session.info.has_chat);
        assert!(registry.get("new").is_none());
        // A list that missed the creation must not hide it before its first turn.
        app.request_refresh();
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[]})).await;
        wait_for(|| !app.shared.refreshing.load(Ordering::SeqCst)).await;
        assert!(app.thread(&id).is_some());
        lock(&app.shared.state).drafts.get_mut("new").unwrap().until = Instant::now();
        app.viewing(&id);
        app.expire_grace();
        assert!(app.is_new_empty(&id));
        assert_eq!(
            app.new_session("/fake", None, None, None, Some("token".into()))
                .await
                .unwrap(),
            id
        );
        app.handle_notification(
            1,
            "turn/started",
            &json!({"threadId":"new","turn":{"id":"first"}}),
        );
        assert!(!app.is_new_empty(&id));
        assert!(lock(&app.shared.state).held.contains("new"));
        app.handle_notification(
            1,
            "turn/completed",
            &json!({"threadId":"new","turn":{"id":"first"}}),
        );
        let released = request(&mut socket, "thread/unsubscribe").await;
        assert_eq!(released["params"]["threadId"], "new");
        result(&mut socket, &released, json!({})).await;
        app.shutdown().await;
    }

    #[tokio::test]
    async fn draft_expiry_and_failed_unsubscribe_do_not_repeat_start() {
        let (app, mut socket) = fake_app().await;
        let id = draft(&app, &mut socket).await;
        app.request_refresh();
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[thread("new")]})).await;
        wait_for(|| !app.shared.refreshing.load(Ordering::SeqCst)).await;
        lock(&app.shared.state).drafts.get_mut("new").unwrap().until = Instant::now();
        app.viewing(&id);
        app.expire_grace();
        let released = request(&mut socket, "thread/unsubscribe").await;
        send_json(
            &mut socket,
            json!({"id":released["id"],"error":{"code":-1,"message":"already gone"}}),
        )
        .await;
        wait_for(|| lock(&app.shared.leases).is_empty()).await;
        assert!(!app.is_new_empty(&id));
        assert!(lock(&app.shared.state).held.is_empty());
        assert_eq!(
            app.new_session("/fake", None, None, None, Some("token".into()))
                .await
                .unwrap(),
            id
        );
        app.shutdown().await;
    }

    #[tokio::test]
    async fn closed_draft_can_resume_on_first_send_but_archive_removes_it() {
        let (app, mut socket) = fake_app().await;
        let id = draft(&app, &mut socket).await;
        app.handle_notification(1, "thread/closed", &json!({"threadId":"new"}));
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[]})).await;
        wait_for(|| !app.shared.refreshing.load(Ordering::SeqCst)).await;
        assert!(app.is_new_empty(&id));
        let send = app.send(&id, "hello");
        let reply = async {
            let first = request(&mut socket, "turn/start").await;
            send_json(
                &mut socket,
                json!({"id":first["id"],"error":{"code":-1,"message":"thread not found"}}),
            )
            .await;
            let resume = request(&mut socket, "thread/resume").await;
            result(&mut socket, &resume, json!({})).await;
            let turn = request(&mut socket, "turn/start").await;
            result(&mut socket, &turn, json!({"turn":{"id":"first"}})).await;
        };
        tokio::join!(send, reply).0.unwrap();
        assert!(!app.is_new_empty(&id));
        assert!(lock(&app.shared.state).held.contains("new"));
        app.viewing(&id);
        app.handle_notification(1, "thread/archived", &json!({"threadId":"new"}));
        assert!(app.thread(&id).is_none());
        assert!(lock(&app.shared.state).viewing.is_empty());
        app.shutdown().await;
    }

    #[tokio::test]
    async fn disconnect_discards_unpublished_draft_even_while_viewing() {
        let (app, mut socket) = fake_app().await;
        let id = draft(&app, &mut socket).await;
        app.viewing(&id);
        drop(socket);
        wait_for(|| app.thread(&id).is_none()).await;
        assert!(!app.is_new_empty(&id));
        assert!(
            app.new_session("/fake", None, None, None, Some("token".into()))
                .await
                .is_err()
        );
        app.shutdown().await;
    }

    #[tokio::test]
    async fn viewing_old_thread_keeps_it_without_subscription_until_grace_ends() {
        let (app, mut socket) = fake_app().await;
        let resume = app.new_session("/fake", None, None, Some("old".into()), None);
        let reply = async {
            let req = request(&mut socket, "thread/read").await;
            result(&mut socket, &req, json!({"thread":thread("old")})).await;
        };
        let (id, ()) = tokio::join!(resume, reply);
        let id = id.unwrap();
        app.viewing(&id);
        app.handle_notification(1, "thread/closed", &json!({"threadId":"old"}));
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[]})).await;
        wait_for(|| !app.shared.refreshing.load(Ordering::SeqCst)).await;
        assert!(app.thread(&id).is_some());
        assert!(lock(&app.shared.state).held.is_empty());
        lock(&app.shared.state)
            .viewing
            .insert("old".into(), Instant::now());
        app.expire_grace();
        app.request_refresh();
        let list = request(&mut socket, "thread/list").await;
        result(&mut socket, &list, json!({"data":[]})).await;
        wait_for(|| app.thread(&id).is_none()).await;
        app.shutdown().await;
    }

    #[tokio::test]
    async fn stop_reads_the_live_turn_if_desktop_started_it_before_connect() {
        let (app, mut socket) = fake_app().await;
        lock(&app.shared.state).upsert_catalog(&active_thread("t"));
        let stop = app.stop("t");
        let reply = async {
            let req = request(&mut socket, "thread/read").await;
            assert_eq!(req["params"], json!({"threadId":"t","includeTurns":true}));
            result(&mut socket,&req,json!({"thread":{"id":"t","turns":[{"id":"done","status":"completed"},{"id":"live","status":"inProgress"}]}})).await;
            let stop = request(&mut socket, "turn/interrupt").await;
            assert_eq!(stop["params"]["turnId"], "live");
            result(&mut socket, &stop, json!({})).await;
        };
        tokio::join!(stop, reply).0.unwrap();
        app.shutdown().await;
    }

    #[tokio::test]
    async fn an_unloaded_thread_follows_the_next_desktop_turn() {
        let (app, mut socket) = fake_app().await;
        lock(&app.shared.state).upsert_catalog(&thread("t"));
        app.viewing("t");
        app.handle_notification(1, "turn/completed", &json!({"threadId":"t"}));
        app.handle_notification(1, "thread/closed", &json!({"threadId":"t"}));
        let list = request(&mut socket, "thread/list").await;
        let mut waiting = active_thread("t");
        waiting["status"] = json!({"type":"active","activeFlags":["waitingOnApproval"]});
        result(&mut socket, &list, json!({"data":[waiting]})).await;
        wait_for(|| {
            app.thread("t")
                .is_some_and(|t| t.info.status == Status::Blocked)
        })
        .await;
        assert!(lock(&app.shared.state).needs_replay("t"));
        app.shutdown().await;
    }

    #[tokio::test]
    async fn a_path_missing_from_the_index_can_be_read_without_resuming() {
        let (app, mut socket) = fake_app().await;
        let partial = json!({"id":"t"});
        lock(&app.shared.state).upsert_catalog(&partial);
        app.request_path("codex-app:t");
        let req = request(&mut socket, "thread/read").await;
        assert_eq!(req["params"], json!({"threadId":"t"}));
        result(&mut socket, &req, json!({"thread":thread("t")})).await;
        wait_for(|| app.thread("t").unwrap().transcript.is_some()).await;
        lock(&app.shared.state).upsert_catalog(&partial);
        assert!(app.thread("t").unwrap().transcript.is_some());
        assert!(lock(&app.shared.state).held.is_empty());
        app.shutdown().await;
    }

    #[tokio::test]
    async fn simultaneous_watches_share_one_replay_through_release() {
        let (app, mut socket) = fake_app().await;
        lock(&app.shared.state).ensure_thread("t").approval_waiting = true;
        app.request_replay("codex-app:t");
        let resume = request(&mut socket, "thread/resume").await;
        app.request_replay("t");
        result(&mut socket, &resume, json!({})).await;
        let release = request(&mut socket, "thread/unsubscribe").await;
        app.request_replay("t");
        result(&mut socket, &release, json!({})).await;
        wait_for(|| lock(&app.shared.state).replaying.is_empty()).await;
        assert!(lock(&app.shared.leases).is_empty());
        app.shutdown().await;
    }

    #[tokio::test]
    async fn start_waits_for_initialize_and_reports_an_ambiguous_result() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app = CodexApp::start_test(format!("ws://{}", listener.local_addr().unwrap()));
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        let start = app.new_session("/fake", None, None, None, None);
        let server = async move {
            handshake(&mut socket).await;
            let _ = request_after_refreshes(&mut socket, "thread/start", json!({"data":[]})).await;
            drop(socket);
        };
        let (outcome, ()) = tokio::join!(biased; start,server);
        assert_eq!(
            outcome.unwrap_err().to_string(),
            super::super::ws::UNCONFIRMED_START
        );
        app.shutdown().await;
    }

    #[tokio::test]
    async fn malformed_start_is_ambiguous_but_rejection_is_definitive() {
        let (app, mut socket) = fake_app().await;
        for (response, unknown) in [
            (json!({"result":{"thread":{}}}), true),
            (json!({"error":{"code":-1,"message":"invalid"}}), false),
        ] {
            let start = app.new_session("/fake", None, None, None, None);
            let server = async {
                let req = request(&mut socket, "thread/start").await;
                let mut frame = response;
                frame["id"] = req["id"].clone();
                send_json(&mut socket, frame).await;
            };
            let (outcome, ()) = tokio::join!(start, server);
            assert_eq!(
                outcome.unwrap_err().to_string() == super::super::ws::UNCONFIRMED_START,
                unknown
            );
        }
        app.shutdown().await;
    }

    #[tokio::test]
    async fn notifications_for_other_threads_add_nothing() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let sent = Arc::new(Notify::new());
        let server_sent = sent.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            handshake(&mut socket).await;
            let list = request(&mut socket, "thread/list").await;
            result(
                &mut socket,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;
            let mut cli = thread("cli");
            cli["source"] = json!("cli");
            for frame in [
                json!({"jsonrpc":"2.0", "method":"thread/started", "params":{"thread":cli}}),
                json!({"jsonrpc":"2.0", "method":"turn/started", "params":{"threadId":"other", "turn":{"id":"x"}}}),
                json!({"jsonrpc":"2.0", "method":"thread/status/changed", "params":{"threadId":"other", "status":{"type":"active"}}}),
                json!({"jsonrpc":"2.0", "method":"item/agentMessage/delta", "params":{"threadId":"other", "itemId":"i"}}),
                json!({"jsonrpc":"2.0", "method":"thread/started", "params":{"thread":thread("desktop")}}),
            ] {
                send_json(&mut socket, frame).await;
            }
            server_sent.notify_one();
            // Keep the socket open until the client is done.
            let _ = tokio::time::timeout(Duration::from_secs(3), socket.next()).await;
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        tokio::time::timeout(Duration::from_secs(3), sent.notified())
            .await
            .unwrap();
        wait_for(|| app.threads().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut ids: Vec<_> = app.threads().into_iter().map(|t| t.id).collect();
        ids.sort();
        assert_eq!(ids, ["desktop", "t"]);
        app.shutdown().await;
        server.await.unwrap();
    }

    #[test]
    fn an_idle_catalog_ends_a_stale_working() {
        let mut state = State::default();
        state.upsert_catalog(&thread("t"));
        let working = |state: &mut State, since: i64| {
            let thread = state.threads.get_mut("t").unwrap();
            thread.socket_status = Some(Status::Working);
            thread.turn_id = Some("turn".into());
            thread.working_since = since;
        };
        let status = |state: &State| state.view("t", &state.threads["t"]).info.status;

        working(&mut state, now_ms() - 1_000);
        state.upsert_catalog(&thread("t"));
        assert_eq!(status(&state), Status::Working, "a turn just started");

        working(&mut state, now_ms() - STALE_WORKING_MS - 1_000);
        state.held.insert("t".into());
        state.upsert_catalog(&thread("t"));
        assert_eq!(
            status(&state),
            Status::Working,
            "held: its own notifications decide"
        );

        state.held.clear();
        state.upsert_catalog(&active_thread("t"));
        assert_eq!(status(&state), Status::Working, "the catalog says active");
        state.upsert_catalog(&thread("t"));
        assert_eq!(status(&state), Status::Idle);
        assert_eq!(state.threads["t"].turn_id, None);
    }

    #[tokio::test]
    async fn disconnect_clears_working_and_unanswered_replay_stays_cleared() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let released = Arc::new(Notify::new());
        let server_released = released.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut first = accept_async(stream).await.unwrap();
            handshake(&mut first).await;
            let list = request(&mut first, "thread/list").await;
            result(
                &mut first,
                &list,
                json!({"data":[thread("t")], "nextCursor":null}),
            )
            .await;
            send_json(
                &mut first,
                json!({"jsonrpc":"2.0", "method":"turn/started", "params":{"threadId":"t", "turn":{"id":"stale-turn"}}}),
            )
            .await;
            send_json(
                &mut first,
                json!({"jsonrpc":"2.0", "id":"answered-on-mac", "method":"item/fileChange/requestApproval", "params":{"threadId":"t", "reason":"Apply?", "availableDecisions":["accept", "decline"]}}),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(first);

            let (stream, _) = listener.accept().await.unwrap();
            let mut second = accept_async(stream).await.unwrap();
            handshake(&mut second).await;
            loop {
                let frame = recv_json(&mut second).await;
                match frame["method"].as_str() {
                    Some("thread/list") => {
                        result(
                            &mut second,
                            &frame,
                            json!({"data":[thread("t")], "nextCursor":null}),
                        )
                        .await;
                    }
                    Some("thread/resume") => {
                        // The request was answered on the Mac, so resume sends no replay.
                        result(&mut second, &frame, json!({})).await;
                    }
                    Some("thread/unsubscribe") => {
                        result(&mut second, &frame, json!({})).await;
                        server_released.notify_one();
                    }
                    Some("turn/start") => {
                        assert!(frame["params"].get("expectedTurnId").is_none());
                        assert!(frame["params"].get("clientUserMessageId").is_none());
                        result(&mut second, &frame, json!({})).await;
                        break;
                    }
                    Some(method) => panic!("unexpected request {method}"),
                    None => panic!("unexpected response"),
                }
            }
        });
        let app = CodexApp::start_test(format!("ws://{address}"));
        wait_for(|| lock(&app.shared.state).pending_for("t").is_some()).await;
        wait_for(|| {
            let state = lock(&app.shared.state);
            state.connected_epoch.is_none() && state.replay.contains("t")
        })
        .await;
        let disconnected = app.threads().remove(0);
        assert_eq!(disconnected.info.status, Status::Idle);
        assert!(disconnected.choices.is_empty());
        assert!(disconnected.activity.is_none());
        assert_eq!(disconnected.working_since, 0);
        tokio::time::timeout(Duration::from_secs(3), released.notified())
            .await
            .unwrap();
        wait_for(|| lock(&app.shared.state).replay.is_empty()).await;
        assert!(lock(&app.shared.state).pending.is_empty());
        assert!(app.threads().remove(0).choices.is_empty());
        app.send("t", "fresh turn").await.unwrap();
        app.shutdown().await;
        server.await.unwrap();
    }

    #[test]
    fn exact_model_commands_and_form_validation() {
        assert!(
            matches!(model_command("/model gpt-6.2"), Some(ModelCommand::Model(model)) if model == "gpt-6.2")
        );
        assert!(
            matches!(model_command("/model --reasoning=high"), Some(ModelCommand::Effort(effort)) if effort == "high")
        );
        assert!(model_command("/model  gpt-6.2").is_none());
        assert!(model_command("/model gpt-6.2 extra").is_none());
        assert!(model_command(" /model gpt-6.2").is_none());

        let specs = vec![QuestionSpec {
            id: "q".into(),
            is_other: false,
            multi: false,
            options: vec!["One".into(), "Two".into()],
        }];
        assert!(
            build_answers(
                &specs,
                &[FormAnswer {
                    picks: vec![],
                    text: Some("Other".into())
                }]
            )
            .is_err()
        );
        assert!(
            build_answers(
                &specs,
                &[FormAnswer {
                    picks: vec![3],
                    text: None
                }]
            )
            .is_err()
        );
        assert!(
            build_answers(
                &specs,
                &[FormAnswer {
                    picks: vec![1, 2],
                    text: None
                }]
            )
            .is_err()
        );
        let answer = build_answers(
            &specs,
            &[FormAnswer {
                picks: vec![2],
                text: None,
            }],
        )
        .unwrap();
        assert_eq!(answer["q"], json!({"answers":["Two"]}));
    }

    #[test]
    fn disconnect_is_epoch_scoped_and_removal_clears_replay() {
        let mut state = State::default();
        state.connected_epoch = Some(1);
        let current = state.ensure_thread("t");
        current.socket_status = Some(Status::Working);
        current.approval_waiting = true;
        current.turn_id = Some("turn-stale".into());
        current.activity = Some("Working".into());
        current.working_since = 123;
        state.pending.insert(
            ("t".into(), "request".into()),
            Pending {
                epoch: 1,
                id: json!("request"),
                kind: PendingKind::Approval {
                    question: "Continue?".into(),
                    choices: vec![],
                    decisions: vec![],
                },
            },
        );

        state.disconnect(2);
        assert_eq!(state.pending.len(), 1);
        assert!(state.replay.is_empty());
        assert_eq!(state.threads["t"].turn_id.as_deref(), Some("turn-stale"));

        state.disconnect(1);
        assert!(state.pending.is_empty());
        assert!(state.replay.contains("t"));
        let current = &state.threads["t"];
        assert_eq!(current.socket_status, None);
        assert!(!current.approval_waiting);
        assert_eq!(current.turn_id.as_deref(), Some("turn-stale"));
        assert_eq!(current.activity, None);
        assert_eq!(current.working_since, 0);
        state.upsert_catalog(&thread("t"));
        assert_eq!(state.threads["t"].turn_id, None);
        assert_eq!(
            state.view("t", &state.threads["t"]).info.status,
            Status::Idle
        );

        state.remove_thread("t");
        assert!(!state.replay.contains("t"));
    }

    #[test]
    fn catalog_idle_does_not_clear_a_live_socket_turn() {
        let mut state = State::default();
        state.upsert_catalog(&thread("t"));
        let current = state.ensure_thread("t");
        current.socket_status = Some(Status::Working);
        current.turn_id = Some("turn-live".into());
        state.upsert_catalog(&thread("t"));
        assert_eq!(state.threads["t"].turn_id.as_deref(), Some("turn-live"));
        assert_eq!(
            state.view("t", &state.threads["t"]).info.status,
            Status::Working
        );
    }

    #[test]
    fn creation_cache_is_bounded_and_prompt_ids_are_stable() {
        let mut state = State::default();
        for index in 0..CREATED_SESSIONS + 1 {
            state.remember_created_session(format!("token-{index}"), format!("t-{index}"), true);
        }
        assert_eq!(state.created_sessions.len(), CREATED_SESSIONS);
        assert_eq!(state.creation_order.len(), CREATED_SESSIONS);
        assert!(!state.created_sessions.contains_key("token-0"));
        assert!(state.created_sessions.contains_key("token-32"));
        assert_eq!(
            stable_client_message_id("token"),
            stable_client_message_id("token")
        );
        assert_ne!(
            stable_client_message_id("token"),
            stable_client_message_id("other-token")
        );
    }

    #[test]
    fn notification_dedupe_is_bounded_and_epoch_independent() {
        let mut state = State::default();
        assert!(state.note_item("t", "item/started", "item-1"));
        assert!(!state.note_item("t", "item/started", "item-1"));
        assert!(state.note_item("t", "item/completed", "item-1"));
        for index in 0..SEEN_ITEMS + 10 {
            state.note_item("t", "item/started", &format!("new-{index}"));
        }
        assert!(state.seen_order.len() <= SEEN_ITEMS);
        assert!(state.seen_items.len() <= SEEN_ITEMS);
    }
}
