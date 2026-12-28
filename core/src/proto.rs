//! Wire protocol between the phone and the Mac.
//!
//! Every request opens its own QUIC bidirectional stream. Frames are a 4-byte big-endian
//! length followed by JSON. One-shot requests get one `Reply`; `WatchSessions` and `Watch`
//! get a stream of `Event`s until either side closes the stream.

use std::collections::HashMap;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const ALPN: &[u8] = b"mau/1";
/// The oldest `Request::Send` the Mac still delivers (see `Request::Send::age_ms`).
pub const SEND_MAX_AGE_MS: i64 = 5 * 60 * 1000;
/// The largest file `Request::Upload` takes.
pub const MAX_UPLOAD: u64 = 40 << 20;
/// The longest take `Request::Transcribe` takes: 10 minutes of 16 kHz mono 16-bit audio
/// and its header.
pub const MAX_TRANSCRIBE: u64 = 10 * 60 * 32_000 + 4096;
const MAX_FRAME: usize = 8 << 20;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Status {
    /// The agent is running a turn.
    Working,
    /// Waiting for the next prompt.
    Idle,
    /// Asking a question or an approval: needs the user.
    Blocked,
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct SessionInfo {
    /// "tmux:%12" or "herdr:w3:p4".
    pub id: String,
    /// "tmux" or "herdr".
    pub backend: String,
    /// "claude", "codex", or another agent's executable name.
    pub agent: String,
    pub title: String,
    pub cwd: String,
    pub status: Status,
    /// Unix milliseconds of the last output or transcript change.
    pub activity_ms: i64,
    /// Whether a transcript was found, so the chat view can be shown.
    pub has_chat: bool,
    /// Unix ms of the last message, yours or the agent's (not tool calls, compaction or
    /// other bookkeeping): the list is sorted by it.
    #[serde(default)]
    pub last_message_ms: i64,
    /// Unix ms of the agent's last message: newer than your last look means unread.
    #[serde(default)]
    pub last_reply_ms: i64,
    /// The agent's messages up to this time (unix ms) were seen: on the Mac (its pane was in
    /// front while you were at the computer, or Herdr marked it seen) or, from hosts that keep
    /// it (`Capabilities::keeps_seen`), on any phone (`Request::Seen`).
    #[serde(default)]
    pub seen_ms: i64,
    /// What the session belongs to in the list: its Herdr space (workspace) name, or for
    /// tmux its folder name.
    #[serde(default)]
    pub group: String,
    /// The Herdr space's id ("w3"): a new session can open in it. None outside Herdr.
    #[serde(default)]
    pub space: Option<String>,
    /// The group's place in its holder's sidebar (1 = top): the Herdr space's, or tmux's
    /// session's; 0 when it has none. Older apps read it only for Herdr spaces.
    #[serde(default)]
    pub space_order: u32,
    /// Tells this session from an earlier one that had the same `id`: Herdr hands a closed
    /// pane's id out again, and tmux its pane ids after a restart. Herdr's terminal id, or the
    /// agent's pid in tmux. None from hosts before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[uniffi(default = None)]
    pub instance: Option<String>,
    /// The session's group in its holder's own sidebar (`backend` names the holder): the Herdr
    /// space's name, tmux's session name. None from older hosts: the app groups by space,
    /// else by folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[uniffi(default = None)]
    pub holder_group: Option<String>,
}

/// Style bits of a `Span`.
pub mod style {
    pub const BOLD: u8 = 1;
    pub const DIM: u8 = 2;
    pub const ITALIC: u8 = 4;
    pub const UNDERLINE: u8 = 8;
    pub const INVERSE: u8 = 16;
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash, uniffi::Record)]
pub struct Span {
    pub text: String,
    /// 0xRRGGBB, or None for the default colour.
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    /// `style::*` bits.
    pub style: u8,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash, Default, uniffi::Record)]
pub struct Line {
    pub spans: Vec<Span>,
}

impl Line {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Role {
    User,
    Assistant,
    /// A tool call: `text` is a one-line summary, `detail` the full input.
    Tool,
    /// Tool output, compaction notices and the like.
    Note,
    /// The agent's summary of the session for someone coming back to it (Claude's recap).
    Recap,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct ChatItem {
    /// Position in the transcript; the phone resumes from the last one it has. An item sent
    /// again with the same index replaces the old one (a tool call that finished).
    pub idx: u64,
    pub role: Role,
    pub text: String,
    /// Tool calls: the full input (a command, or a small diff for edits).
    pub detail: Option<String>,
    pub at_ms: i64,
    #[serde(default)]
    pub tool: Option<Tool>,
    /// `detail` or the tool output was cut short; `Request::Item` has the rest.
    #[serde(default)]
    pub clipped: bool,
    /// Who sent the message when it came from another terminal (`<hc from="t77">…</hc>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[uniffi(default = None)]
    pub from: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Tool {
    /// The agent's tool name: "Bash", "Edit", "Read", "exec"…
    pub name: String,
    pub state: ToolState,
    /// What it returned, clipped.
    pub output: Option<String>,
    /// The call started a subagent: watch `<session id>#<agent>` for its own chat.
    #[serde(default)]
    pub agent: Option<String>,
    /// The files an edit changed (full paths), for the turn's list of changes.
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ToolState {
    Running,
    Done,
    Failed,
}

/// A step of the agent's plan (Claude's tasks or todos, Codex's plan).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct PlanStep {
    pub text: String,
    pub state: StepState,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StepState {
    Pending,
    Active,
    Done,
}

/// How much of a subscription window is used up.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Limit {
    /// "5h", "7d"…
    pub label: String,
    pub used_pct: f64,
    /// Unix ms when the window resets; 0 when unknown.
    pub resets_ms: i64,
    /// What the window is called, a key into `Capabilities::words` or the words themselves;
    /// None from hosts before it: `label` stands for it.
    #[serde(default)]
    #[uniffi(default = None)]
    pub name: Option<String>,
    /// The part of the account it covers ("Gemini"), as written; None: all of it.
    #[serde(default)]
    #[uniffi(default = None)]
    pub scope: Option<String>,
    /// What is left, for a limit not counted in percent ("$6"); None: 100 less `used_pct`.
    #[serde(default)]
    #[uniffi(default = None)]
    pub left: Option<String>,
}

/// Something counted next to an agent's limits: tokens today.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct UsageCount {
    /// A key into `Capabilities::words`, or the words themselves.
    pub name: String,
    pub value: u64,
}

/// A Herdr space (workspace) a new session can open in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Space {
    pub id: String,
    pub name: String,
    /// Its place in Herdr's sidebar (1 = top).
    pub number: u32,
    /// The holder it is in (`SessionInfo::backend`: "herdr", "herdr-gui"); None from hosts
    /// before it, whose spaces are all Herdr TUI's.
    #[serde(default)]
    pub holder: Option<String>,
    /// The folder its sessions work in (most of them, in Herdr TUI); None when it has none,
    /// and from hosts before it.
    #[serde(default)]
    pub folder: Option<String>,
}

/// Where New Session can open an agent on the computer now.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct Places {
    pub spaces: Vec<Space>,
    /// The holders it can start in now, in the list's order ("herdr", "herdr-gui", "tmux"; the
    /// Codex app is an agent of `Capabilities`); None from hosts before it, which pick one
    /// themselves.
    pub starts: Option<Vec<String>>,
    /// The holders a new space can be made in now (`NewSession::space` "new"): Herdr TUI
    /// running, Herdr GUI with its window open; None from hosts before it, where only Herdr
    /// TUI makes one.
    pub makes: Option<Vec<String>>,
}

/// One folder on the Mac and the folders in it, for picking where a session runs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Dir {
    /// Absolute path.
    pub path: String,
    /// The folders inside, by name, sorted; hidden ones left out.
    pub children: Vec<String>,
}

/// A model an agent can start with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct AgentModel {
    /// `AgentSpec::id`.
    pub agent: String,
    /// What goes after the agent's --model.
    pub id: String,
    pub name: String,
}

/// What a computer's agents and the places its sessions run in can do, and what they are
/// called (`Request::Capabilities`). The apps only draw it: a new agent, model, mode or holder
/// needs a new host, never a new app.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct Capabilities {
    /// The agents the host knows, those New Session can start first, in its order.
    #[serde(default)]
    pub agents: Vec<AgentSpec>,
    /// The holders (`SessionInfo::backend`), in the order of the list's tabs.
    #[serde(default)]
    pub holders: Vec<Named>,
    /// The words for every `name` here: language ("en", "ru") → key → text. The app shows
    /// them in its own language, else in English, else the key as it is.
    #[serde(default)]
    pub words: HashMap<String, HashMap<String, String>>,
    /// The host keeps what the phones have seen (`Request::Seen`) and counts it in
    /// `SessionInfo::seen_ms`: that is what is read, on every phone. Hosts before it leave it
    /// out; then each phone keeps its own.
    #[serde(default)]
    #[uniffi(default = false)]
    pub keeps_seen: bool,
}

/// An id and its name, a key into `Capabilities::words`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// One agent: what it is called and what the phone may offer for it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, uniffi::Record)]
pub struct AgentSpec {
    /// `SessionInfo::agent`: "claude".
    pub id: String,
    /// A key into `Capabilities::words`.
    pub name: String,
    /// New Session can start it.
    #[serde(default)]
    pub starts: bool,
    /// The host reads its chat (a new session's comes a moment after it starts).
    #[serde(default)]
    pub chat: bool,
    /// The models it starts with and switches to.
    #[serde(default)]
    pub models: Vec<AgentModel>,
    /// What is typed to switch the model mid-session, "{}" standing for `AgentModel::id`;
    /// None: it cannot be switched from the phone.
    #[serde(default)]
    pub switch_model: Option<String>,
    /// The model and the effort change only between turns.
    #[serde(default)]
    pub idle_only: bool,
    /// How hard it can think, least first (`name`: a key into `Capabilities::words`).
    #[serde(default)]
    pub efforts: Vec<Named>,
    /// What is typed to set the effort, "{}" standing for its id.
    #[serde(default)]
    pub effort_command: Option<String>,
    /// Its permission modes (`Request::SetMode`) in the order it cycles them; the first is
    /// the usual one. Empty: it has none the phone can set.
    #[serde(default)]
    pub modes: Vec<Named>,
    /// What is typed to compact its context; None: it cannot.
    #[serde(default)]
    pub compact: Option<String>,
    /// A message queued while it works can go at once (`Request::Key` "SendNow").
    #[serde(default)]
    pub send_now: bool,
    /// It runs "! command" in its shell (the chat's run buttons).
    #[serde(default)]
    pub shell: bool,
    /// Its usual "/" commands, for when its computer cannot be asked (`Request::Complete`).
    #[serde(default)]
    pub commands: Vec<String>,
}

/// The same as JSON, for the apps to keep the last one they were sent.
#[uniffi::export]
pub fn capabilities_to_json(capabilities: Capabilities) -> String {
    serde_json::to_string(&capabilities).unwrap_or_default()
}

/// What `capabilities_to_json` wrote; None when it cannot be read.
#[uniffi::export]
pub fn capabilities_from_json(json: String) -> Option<Capabilities> {
    serde_json::from_str(&json).ok()
}

/// A conversation on the Mac that no pane runs now: it can be resumed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct PastSession {
    /// "claude" or "codex".
    pub agent: String,
    /// Claude's session id or Codex's thread id.
    pub id: String,
    pub cwd: String,
    /// Its first message, clipped.
    pub title: String,
    /// Unix ms of its last write.
    pub last_ms: i64,
}

/// A suggestion for the composer: what to put in place of the word being typed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Completion {
    /// "/compact", "@src/ui/LoginView.swift".
    pub insert: String,
    pub title: String,
    /// What a command does, or the folder a file is in.
    pub detail: String,
}

/// One agent's subscription limits (they belong to the account, not to a session). The apps
/// draw whatever comes, in this order: a new agent or kind of limit needs only a new host.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct AgentUsage {
    /// `AgentSpec::id`, or an id of its own with a `name`.
    pub agent: String,
    pub limits: Vec<Limit>,
    /// A key into `Capabilities::words`, or the words themselves; None: the agent's name.
    #[serde(default)]
    #[uniffi(default = None)]
    pub name: Option<String>,
    #[serde(default)]
    #[uniffi(default = [])]
    pub counts: Vec<UsageCount>,
}

/// What the session runs on and how much room it has left, plus the agent's plan.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, uniffi::Record)]
pub struct Meta {
    /// "Opus 5.5", "gpt-6-astra".
    pub model: Option<String>,
    /// Share of the context window in use, 0–100.
    pub context_pct: Option<f64>,
    pub limits: Vec<Limit>,
    pub plan: Vec<PlanStep>,
    /// What the agent left running in the background (commands, watchers, subagents): it may
    /// look idle while these still work for it.
    #[serde(default)]
    pub background: Vec<BgTask>,
    /// Claude's permission mode, as its footer shows it: "default", "acceptEdits", "plan",
    /// "auto", "bypass".
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct BgTask {
    pub text: String,
    /// "command", "monitor" or "agent".
    pub kind: String,
    /// Unix ms when it started.
    pub since_ms: i64,
    /// The call that started it: a subagent's chat is `<session id>#<call>`.
    #[serde(default)]
    pub call: String,
    /// Where Claude Code writes its output on the Mac (`Request::TaskOutput` reads it).
    #[serde(default)]
    pub output: Option<String>,
    /// What runs (a command, what a watcher waits for), clipped.
    #[serde(default)]
    pub command: Option<String>,
}

/// Claude's own question form (AskUserQuestion): one or more questions, each with options,
/// some allowing several picks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct QuestionForm {
    pub questions: Vec<FormQuestion>,
    /// Identifies a particular pending request, even if the agent asks the same thing twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[uniffi(default = None)]
    pub request_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct FormQuestion {
    pub question: String,
    /// A short tag ("Color").
    pub header: String,
    /// Several options may be picked.
    pub multi: bool,
    pub options: Vec<FormOption>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct FormOption {
    pub label: String,
    pub description: String,
}

/// Your answer to one question of a `QuestionForm`: the options picked (1-based), or your own text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct FormAnswer {
    pub picks: Vec<u32>,
    pub text: Option<String>,
}

/// One option of a question the agent shows (approval dialogs and the like).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Choice {
    /// The key that picks it, e.g. "1".
    pub key: String,
    pub label: String,
    pub selected: bool,
}

/// A relay: where the phone and the host meet when there is no direct path between them. Ours
/// unless the person picks their own (`Request::SetRelay`). `url`: `https://…` (or `http://`
/// for a local `iroh-relay --dev`); `token`: its access token, if it asks for one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Relay {
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Request {
    /// The first request on every connection. `secret`: the one from the QR; a phone the Mac
    /// does not know yet is let in only with the current one. `Reply::Ok` or `Reply::Unpaired`.
    Hello { secret: Option<String> },
    Ping,
    /// Stream of `Event::Sessions`, sent on every change.
    WatchSessions,
    /// Stream of chat items (from `chat_from`), state and meta for one session.
    /// `<session id>#<agent>` (see `Tool::agent`) streams a subagent's chat and state instead.
    /// `chat_key`: the transcript the phone's cached chat came from; a different one now
    /// means the chat starts over.
    Watch {
        id: String,
        chat_from: u64,
        #[serde(default)]
        chat_key: Option<String>,
    },
    /// One chat item in full (the stream clips long tool output and input).
    Item { id: String, idx: u64 },
    /// A speech model's files, as the Mac has them (it starts fetching them if needed).
    Model { name: String },
    /// One model file from `offset`: `Reply::Ok`, then the raw bytes to the end of the stream.
    ModelFile { name: String, path: String, offset: u64 },
    /// Paste `text` into the session and press Enter if `submit`. `msg_id` makes retries safe.
    /// `age_ms`: how long ago you pressed Send, by the phone's own clock at this attempt (the
    /// two clocks need not agree); the Mac refuses a message older than `SEND_MAX_AGE_MS` so a
    /// command typed offline never lands hours later. 0 = unknown.
    Send {
        id: String,
        text: String,
        submit: bool,
        msg_id: String,
        #[serde(default)]
        age_ms: i64,
    },
    /// Press one key: "1".."9", "Enter", "Escape", "Up", "Down", "Tab", or "SendNow" (Claude
    /// Code's Ctrl+X Ctrl+S: a queued message goes at once).
    Key { id: String, key: String },
    /// `resume`: a past conversation's id (`PastSession::id`) to continue instead of a new one.
    NewSession {
        agent: String,
        cwd: String,
        prompt: Option<String>,
        #[serde(default)]
        resume: Option<String>,
        /// Set by the phone so a retry after a lost reply gets the same session, not a second one.
        #[serde(default)]
        token: Option<String>,
        /// The Herdr space (`SessionInfo::space`) to open it in; None = where `cwd` already
        /// runs, or a new space.
        #[serde(default)]
        space: Option<String>,
        /// `AgentModel::id` to start with; None = the agent's own default.
        #[serde(default)]
        model: Option<String>,
        /// The holder to open it in (`Places::starts`); None = the host picks, as before.
        #[serde(default)]
        holder: Option<String>,
        /// The name of the space made for it (`space` "new"); None = called after its folder.
        #[serde(default)]
        space_name: Option<String>,
    },
    /// Conversations on the Mac that no pane runs: `Reply::Recent`.
    Recent,
    Folders,
    /// Herdr's spaces in sidebar order, and the holders a session can start in:
    /// `Reply::Spaces` (no spaces without Herdr).
    Spaces,
    /// The models each agent can start with: `Reply::AgentModels`. Kept for older apps:
    /// `Capabilities` has them too.
    AgentModels,
    /// The host's agents, holders and their words: `Reply::Capabilities`. Hosts from before
    /// answer `Reply::Err`.
    Capabilities,
    /// The folders in `path` ("" = home): `Reply::Dir`.
    Dir { path: String },
    /// `key`: 32 bytes, hex; the Mac encrypts what it pushes with it (AES-GCM), so the push
    /// relay and Apple see only ciphertext. Without it a push says nothing about the agent.
    RegisterPush {
        token: String,
        env: String,
        #[serde(default)]
        key: Option<String>,
    },
    /// The phone lets this computer go: it forgets the phone, and with it the phone's push
    /// registrations, so nothing it pushes reaches a phone that can no longer open it.
    /// `Reply::Ok`. Hosts from before answer `Reply::Err`.
    Leave,
    /// Pick choice `key` of the question the agent asks, but only if it still asks
    /// `question` (an answer from a notification may arrive late).
    Answer { id: String, key: String, question: Option<String> },
    /// Fills in the agent's question form, one answer per question, and submits it.
    AnswerForm {
        id: String,
        answers: Vec<FormAnswer>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
    },
    /// A Live Activity token: `start` = the app's push-to-start token, otherwise the update
    /// token of the activity that is running.
    RegisterLive {
        token: String,
        env: String,
        start: bool,
        #[serde(default)]
        key: Option<String>,
    },
    /// Your own name for a session, shown instead of the agent's title ("" = back to it).
    Rename { id: String, title: String },
    /// The session's replies up to `ms` (its `last_reply_ms` as the phone has it) were seen on
    /// this phone: `Reply::Ok`. `instance`: the session's as the phone had it; another one under
    /// the same id now is not marked. Hosts before it fail to read the request and drop the stream.
    Seen {
        id: String,
        ms: i64,
        #[serde(default)]
        instance: Option<String>,
    },
    /// Closes the session's pane, ending the agent.
    Close { id: String },
    /// A picture on the Mac the agent mentioned (an absolute path): `Reply::Ok`, then its bytes.
    Image { path: String },
    /// A file session `id`'s agent wrote or named, `path` as it wrote it (absolute, "~/…", or
    /// relative to the session's folder): `Reply::File`, nothing more.
    FileInfo { id: String, path: String },
    /// The same file with its contents: `Reply::File`, then its `size` bytes, unless `have`
    /// is its `modified_ms` (the phone's copy is current); then the stream ends there.
    File {
        id: String,
        path: String,
        #[serde(default)]
        have: Option<i64>,
    },
    /// Switches Claude's permission mode (Shift+Tab until its footer says so).
    SetMode { id: String, mode: String },
    /// Moves the host to another relay (`None`: back to ours), for every phone paired with
    /// it. The host first checks that it can reach the relay, answers `Reply::Ok`, then hangs
    /// up and comes back on the new one. Hosts from before answer nothing.
    SetRelay {
        #[serde(default)]
        relay: Option<Relay>,
    },
    /// Suggestions for the word being typed: "/co…" for commands, "@log…" for files.
    Complete { id: String, word: String },
    /// The end of a background task's output (`BgTask::output`): `Reply::Output`.
    TaskOutput { path: String },
    /// A file for the agent (a photo): this frame, then `size` raw bytes. `Reply::Uploaded`
    /// says where the Mac put it.
    Upload { name: String, size: u64 },
    /// A dictation kept for training speech models: this frame, then `size` raw WAV bytes.
    /// `id` makes retries safe; `at`: when it was recorded (Unix ms). `Reply::Ok`.
    Dictation { id: String, at: i64, text: String, engine: String, size: u64 },
    /// A take for the computer to turn into text with its own Whisper: this frame, then `size`
    /// raw bytes of a WAV (16 kHz mono 16-bit, at most `MAX_TRANSCRIBE`). `languages`: the
    /// phone's, as Whisper codes ("en", "ru"), most preferred first; the take is read in the
    /// likeliest of them (none: in whatever Whisper hears). While the phone waits the host
    /// answers `Reply::Preparing` (it is getting its speech model) and `Reply::Transcribing`,
    /// each every few seconds, then `Reply::Heard` or `Reply::Err`. A host from before fails to
    /// read the request and drops the stream.
    Transcribe {
        size: u64,
        #[serde(default)]
        languages: Vec<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Reply {
    Ok,
    /// This Mac does not know this phone: scan its QR again.
    Unpaired,
    Pong,
    Err { message: String },
    Created { id: String },
    Folders { list: Vec<String> },
    Item { item: ChatItem },
    Model { info: ModelInfo },
    Uploaded { path: String },
    Output { text: String },
    Completions { items: Vec<Completion> },
    Recent { list: Vec<PastSession> },
    Spaces {
        list: Vec<Space>,
        /// `Places::starts`; hosts before it leave it out.
        #[serde(default)]
        starts: Option<Vec<String>>,
        /// `Places::makes`; hosts before it leave it out.
        #[serde(default)]
        makes: Option<Vec<String>>,
    },
    AgentModels { list: Vec<AgentModel> },
    Capabilities { capabilities: Capabilities },
    Dir { dir: Dir },
    File { file: RemoteFile },
    /// A `Transcribe` waits for the computer's speech model, which it is downloading (or
    /// checking): `done` of `total` bytes are there.
    Preparing { done: u64, total: u64 },
    /// A `Transcribe` is being worked on (or waits for the one before it).
    Transcribing,
    /// What a `Transcribe` heard.
    Heard { heard: Heard },
}

/// Speech turned into text on the computer (`Request::Transcribe`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct Heard {
    /// What was said; "" when nothing was (silence, noise).
    pub text: String,
    /// The language it was read in, as a Whisper code ("en"); None when not known.
    #[serde(default)]
    pub language: Option<String>,
}

/// A file on the Mac an agent wrote or named (`Request::FileInfo`, `Request::File`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct RemoteFile {
    /// Where it is: absolute, links resolved.
    pub path: String,
    pub size: u64,
    /// Last changed, Unix ms.
    pub modified_ms: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct ModelFile {
    /// Relative to the model's folder.
    pub path: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, uniffi::Record)]
pub struct ModelInfo {
    /// Where the Mac gets it.
    pub source: String,
    /// All files are on the Mac.
    pub ready: bool,
    pub files: Vec<ModelFile>,
    /// Bytes the Mac has of `total`.
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Event {
    Sessions { list: Vec<SessionInfo> },
    /// The accounts' limits, on the sessions stream; sent when they change.
    Usage { usage: Vec<AgentUsage> },
    /// `reset`: a different transcript (/clear, /resume): drop what you have first.
    Chat {
        items: Vec<ChatItem>,
        #[serde(default)]
        reset: bool,
        /// Which transcript these items come from (sent with the first batch).
        #[serde(default)]
        key: Option<String>,
    },
    /// `activity`: what the agent is doing right now, off its spinner line
    /// ("Billowing… 7m 26s"), while it works.
    State {
        status: Status,
        choices: Vec<Choice>,
        #[serde(default)]
        activity: Option<String>,
        /// The question above the choices, while blocked.
        #[serde(default)]
        question: Option<String>,
        /// Claude's question form, while it waits for one to be filled in.
        #[serde(default)]
        form: Option<QuestionForm>,
    },
    /// Model, context, limits and plan; sent when they change.
    Meta { meta: Meta },
    /// The session ended (pane closed).
    Gone,
}

pub async fn write<T: Serialize>(w: &mut (impl AsyncWrite + Unpin), msg: &T) -> anyhow::Result<()> {
    let body = serde_json::to_vec(msg)?;
    w.write_all(&(body.len() as u32).to_be_bytes()).await?;
    w.write_all(&body).await?;
    Ok(())
}

/// Reads one frame; `None` at a clean end of stream.
pub async fn read<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> anyhow::Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len) as usize;
    anyhow::ensure!(len <= MAX_FRAME, "frame too large: {len}");
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(Some(serde_json::from_slice(&body)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_instance_is_optional_both_ways() {
        // A host from before `instance`: still read.
        let old = r#"{"id":"herdr:w1:p1","backend":"herdr","agent":"claude","title":"t","cwd":"/a","status":"Idle","activity_ms":0,"has_chat":true}"#;
        let s: SessionInfo = serde_json::from_str(old).unwrap();
        assert_eq!(s.instance, None);
        // None is not written, so an older app reads the same as before.
        assert!(!serde_json::to_string(&s).unwrap().contains("instance"));
        let new = SessionInfo { instance: Some("term_1".into()), ..s };
        let back: SessionInfo = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(back.instance.as_deref(), Some("term_1"));
    }

    #[test]
    fn holder_group_is_optional_both_ways() {
        // A host from before `holder_group`: still read, and the app groups as it did.
        let old = r#"{"id":"tmux:%1","backend":"tmux","agent":"claude","title":"t","cwd":"/a","status":"Idle","activity_ms":0,"has_chat":true}"#;
        let s: SessionInfo = serde_json::from_str(old).unwrap();
        assert_eq!(s.holder_group, None);
        assert!(!serde_json::to_string(&s).unwrap().contains("holder_group"));
        // An older app ignores the field it does not know.
        let new = SessionInfo { holder_group: Some("main".into()), space_order: 2, ..s };
        let json = serde_json::to_string(&new).unwrap();
        let back: SessionInfo = serde_json::from_str(&json).unwrap();
        assert_eq!((back.holder_group.as_deref(), back.space_order), (Some("main"), 2));
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v.as_object_mut().unwrap().insert("unknown_later".into(), 1.into());
        assert!(serde_json::from_value::<SessionInfo>(v).is_ok());
    }

    #[test]
    fn old_forms_have_no_request_id() {
        let old = r#"{"AnswerForm":{"id":"a","answers":[]}}"#;
        let req: Request = serde_json::from_str(old).unwrap();
        assert!(matches!(req, Request::AnswerForm { request_id: None, .. }));
        assert_eq!(serde_json::to_string(&req).unwrap(), old);
        let form: QuestionForm = serde_json::from_str(r#"{"questions":[]}"#).unwrap();
        assert_eq!(form.request_id, None);
        let tagged = QuestionForm { request_id: Some("two".into()), ..form };
        assert_eq!(serde_json::from_value::<QuestionForm>(serde_json::to_value(&tagged).unwrap()).unwrap(), tagged);
    }

    #[test]
    fn places_are_optional_both_ways() {
        // A host from before: spaces without a holder, no starts; the app lets it pick.
        let old = r#"{"Spaces":{"list":[{"id":"w1","name":"mau","number":1}]}}"#;
        let Reply::Spaces { list, starts, makes } = serde_json::from_str(old).unwrap() else { panic!() };
        assert_eq!((list[0].holder.as_deref(), list[0].folder.as_deref(), starts, makes), (None, None, None, None));
        // An older app reads a newer host's reply and sends what a newer host reads.
        let new = Reply::Spaces { list: vec![Space { id: "s".into(), name: "mau".into(), number: 2, holder: Some("herdr-gui".into()), folder: Some("/a".into()) }], starts: Some(vec!["herdr-gui".into()]), makes: Some(vec![]) };
        let mut v = serde_json::to_value(&new).unwrap();
        assert_eq!(serde_json::from_value::<Reply>(v.clone()).unwrap(), new);
        for field in ["holder", "folder"] {
            v["Spaces"]["list"][0].as_object_mut().unwrap().remove(field);
        }
        for field in ["starts", "makes"] {
            v["Spaces"].as_object_mut().unwrap().remove(field);
        }
        assert!(serde_json::from_value::<Reply>(v).is_ok());
        let req: Request = serde_json::from_str(r#"{"NewSession":{"agent":"claude","cwd":"/a","prompt":null}}"#).unwrap();
        assert!(matches!(req, Request::NewSession { holder: None, space_name: None, .. }));
    }

    #[test]
    fn usage_reads_with_fields_left_out() {
        let old = r#"{"agent":"claude","limits":[{"label":"5h","used_pct":34.0,"resets_ms":7}]}"#;
        let u: AgentUsage = serde_json::from_str(old).unwrap();
        assert!(u.name.is_none() && u.counts.is_empty() && u.limits[0].name.is_none() && u.limits[0].left.is_none());
    }

    #[test]
    fn capabilities_read_with_fields_left_out() {
        // A later host may add fields; one that leaves some out still reads.
        let c: Capabilities = serde_json::from_str(r#"{"agents":[{"id":"x","name":"agent.x","later":1}],"more":true}"#).unwrap();
        assert_eq!(c.agents[0].id, "x");
        assert!(c.agents[0].models.is_empty() && c.agents[0].switch_model.is_none() && c.holders.is_empty());
        assert!(!c.keeps_seen, "a host from before keeps no phone's marks");
        let json = capabilities_to_json(c.clone());
        assert_eq!(capabilities_from_json(json), Some(c));
        assert_eq!(capabilities_from_json("not json".into()), None);
    }

    #[test]
    fn chat_item_from_is_optional_both_ways() {
        let old = r#"{"idx":0,"role":"User","text":"hi","detail":null,"at_ms":1}"#;
        let item: ChatItem = serde_json::from_str(old).unwrap();
        assert_eq!(item.from, None);
        assert!(!serde_json::to_string(&item).unwrap().contains("from"));
        let peer = ChatItem { from: Some("t77".into()), ..item };
        let json = serde_json::to_string(&peer).unwrap();
        let back: ChatItem = serde_json::from_str(&json).unwrap();
        assert_eq!(back.from.as_deref(), Some("t77"));
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v.as_object_mut().unwrap().insert("unknown_later".into(), 1.into());
        assert!(serde_json::from_value::<ChatItem>(v).is_ok());
    }
}
