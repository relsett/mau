# Feature map

What Mau does, where each feature lives and what tests it. Read it before starting a feature;
update it in the same PR that adds, changes or removes one.

What other branches are changing right now is not kept here (a branch's edits to this file are
invisible to the others until it merges): run `scripts/in-flight` to list them and their overlap
with yours. The hot spots below are where parallel branches collide most.

## Shared hot spots
- `core/src/proto.rs` — every new request/reply/event is a variant here; parallel additions conflict and change the wire format for both sides.
- `core/src/client.rs` — the phone's `Mau` object: one UniFFI method per request, reconnect and resend logic (and which relay it looks for the host on).
- `core/src/lib.rs` — `bind`, tickets and relays: both sides bind through it.
- `host/src/server.rs` — the request `match` in one function; every protocol change lands here (most-changed host file).
- `ios/App/AppModel.swift` — what every screen calls; one method per user action (most-changed app file).
- `ios/App/Backend.swift` + `ios/App/Demo.swift` — each new request needs `Backend`, `LiveBackend` and `DemoBackend` (the demo also drives UI tests).
- `ios/App/Localizable.xcstrings` — one JSON file for every UI string; merges conflict often. Plural forms live here too.
- `ios/project.yml` — targets, build number, Info.plist keys, shared files per target (XcodeGen).
- `ios/App/SessionView.swift` — the session screen: composer and every card above it (question, plan, status, changes).
- `ios/App/ChatView.swift` / `ChatRows.swift` — every new kind of chat row.
- `ios/App/SessionsView.swift` — list, menu, toolbar, tabs, context menus.
- `host/src/sessions.rs` — the once-a-second scan; status, transcript and push triggers.
- `host/src/push.rs` — alerts and Live Activity content; anything that should notify.
- `host/src/agent.rs` — per-agent differences (Claude/Codex/Oh My Pi); a new agent behaviour goes here.
- `host/src/e2e.rs`, `scripts/fake-agent/claude`, `ios/UITests/MauUITests.swift` — the fake agent and the tests that script it; new behaviours usually extend all three.
- `ios/UITests/MauPhoneTour.swift` — one long ordered tour on the real phone.

## Pairing & connection

### Pairing by QR
`mau pair` shows a QR with a one-time secret, good for 3 minutes (`SECRET_TTL`); the phone scans or pastes it once, then the Mac knows it by key. In a terminal the QR has colors of its own (black on white, `qr_ansi`), so a dark theme or line spacing does not break it, and `mau pair` waits for the phone and prints "Paired: <id>". A phone paired without anyone looking (the host's own QR) is told of on the next `mau pair`, `mau phones` or `mau relay` (`Phone::seen`, `take_unseen`). Handshakes: a paired phone's skip the shared places; a caller the Mac doesn't know takes one of 16, at most 2 at once, and has 5 s for its `Hello` (`Gate`). A forgotten phone gets no further request (checked per request, `is_paired` reads `phones.json` again only when it was replaced) and its open streams close within a second. `mau phones` says when each phone was last connected (`Phone::last_ms`, written by `touch` only when it is an hour off, so a phone connected all day costs a write an hour; hosts from before ignore it).
- Code: `host/src/pairing.rs`, `host/src/main.rs` (pair/phones/forget), `core/src/lib.rs` (ticket), `ios/App/RootView.swift` (`PairingView`), `ios/App/QRScanner.swift`, `ios/App/AppModel.swift` (`pair`)
- Protocol: `Hello { secret }` → `Ok` / `Unpaired`
- Words: the screens say "computer", not Mac or host (Linux works too). Before the first connection the pairing screen says the trial in two sentences: 14 days, then Mau stops connecting through our relay until a one-time purchase (with the App Store's price once StoreKit gives it), or a relay of one's own for free (`PairingView.trialNote`); only while the trial has not started (`saysTrial`), so adding a computer later does not repeat it.
- Tests: main.rs `the_terminal_code_has_its_own_colors`; pairing.rs `one_time_secret`, `secret_expires`, `phones_from_before_count_as_told`, `another_process_waits_for_the_lock`, `last_seen_is_written_once_an_hour`; server.rs `strangers_cannot_keep_a_paired_phone_out`, `the_first_frame_is_small`; lib.rs `parses_a_ticket_*`, `ticket_round_trips`; UI `MauDemoTests.testTryTheDemoFromPairing`

### Several hosts
Besides the Mac, more hosts (a Linux server with mau-host) are added from Settings → Computers → Add computer: scan or paste the code `mau-host pair` shows. The sheet says it is connecting, then "Connected to <host>" with Show sessions; a code turned away or a host that does not answer says why. Computers → each one (the Mac too, by the name its code gives): Rename, Forget. Their sessions join the one list, grouped as "<host> · <group>"; the row above the list (All computers, the Mac, each host, with a dot for online) shows one host at a time, with its own empty state. Their ids carry the host (`~<16 hex>~<id>`, `HostID`), so stores, drafts, notifications and the watch tell them apart and every request goes to the right host. Each has its own link, phone key and push key; a notification it sends opens with its key and routes back to it; forgetting one asks it to forget the phone (`Request::Leave`). Adding a host whose identity an earlier install of the app left in the keychain (deleted without forgetting it) starts a new identity and push key towards it: the app's defaults remember which identities this install made or used (`Connection.markOwn`, `ExtraHost.dropStale`). New Session asks which host. The Live Activity and the speech model stay the Mac's. The pairing code names its host after `#` (`mau1:…#my-server`). Paste is the system's Paste button (no permission prompt).
- Code: `ios/Crypt/HostID.swift`, `ios/App/Hosts.swift` (`ExtraHost`), `ios/App/AppModel.swift` (`publish`, `attach`, `addHost`, `waitFor`, `settle`, `forgetHost`, `primaryName`, `lost`, `reaches`), `ios/App/Backend.swift` (`LiveBackend` routing), `ios/Crypt/PushKey.swift` (other hosts' keys, `openFrom`), `ios/App/Connection.swift` (`keyAccount`), `ios/App/NewSessionView.swift` (host picker), `ios/App/SessionsView.swift` (`hosts`, `hostRow`, `chosenHost`), `ios/App/RootView.swift` (`PairingView`: connecting, `connected`), `host/src/main.rs` (`qr_text`), `host/src/server.rs` (`Leave`)
- Flag: `MAU_TICKET2`, `MAU_TICKET2_NAME`, `MAU_TEST_CODE` (tests, Debug), `MAU_TEST_REPAIR=1` (the pairing screen over the paired Mac); `SECOND=1 scripts/test-ios`
- Tests: `HostsTests` (all); main.rs `the_code_names_the_computer`; UI `test39_addHostByPaste`, `test40_secondComputer`; phone `MauPhoneLinuxPrimary` (a Linux server as the only host: list, menu, New Session, a real Claude), `MauPhoneHosts` (`testServerSessionNextToTheMacs`, `testAddHostByPaste`: the Mac plus the real Linux server)

### Link to the Mac (iroh, reconnect)
One QUIC connection, direct or via our relay, kept alive across network changes and suspension; watches resume where they stopped. Connecting/Updating/No connection to the host said only when it lasts. Every connect gets a new endpoint (an old one's relay backoff hears no wake); a network change ends a connect under way. Behind a VPN on iOS a failed connect takes turns binding the physical address, and a relay-only link moves there once per network for a direct path, back at once if that does not connect (`Ways`). On Android the core gets the app's context at start, so iroh's DNS reads the network's (the VPN's) resolvers.
- Code: `core/src/client.rs` (`run`, `Ways`), `core/src/lib.rs` (relay URL, pinned IP, debug log), `core/src/android.rs` (the context), `core/build.rs` (relay token), `ios/App/Connection.swift`, `ios/Shared/PhysicalIP.swift`, `ios/App/RootView.swift` (`LinkWatch`, `LinkLabel`, `LinkSubtitle`)
- Protocol: `Ping`, ALPN `mau/1`
- Flag: `MAU_RELAY_URL`, `MAU_RELAY_FALLBACK_URL` (run time; the second only, empty: none), `MAU_RELAY_TOKEN` (build; optional, without it the build cannot use our relay), `MAU_DEMO_LOST=1` (demo)
- Tests: client.rs `a_stopped_connection_fails_requests_at_once`, `a_stalled_transfer_fails`, `a_transfer_stops_at_the_expected_size`, `without_a_vpn_every_connect_binds_all_interfaces`, `behind_a_vpn_failures_take_turns_between_the_two_ways`, `a_failed_move_for_a_direct_path_goes_back_at_once`, `a_move_that_connects_stays`, `another_network_starts_over`; lib.rs `fake_ips_are_not_the_relay`; UI `testN7_reconnect`, `test35_backFromHomeIsNotUpdatingForever`

### Relays: ours or your own
Settings → Relays lists the relays the phone knows: ours ("Mau relay") and the person's own. Add a relay checks from the phone that it gets in (address, optional token) before listing it; a swipe removes one, ours too ("Put the Mau relay back"). Under Hosts each host shows the relay it listens on; picking another (confirmed) asks that host to move (`Request::SetRelay`): it checks it can reach the relay, keeps it in `relay.json`, hangs up and listens there with the same identity, and the phone follows (`Mau::move_host`). Before asking, the phone checks it can get into the relay itself. `http://` is taken only for a relay on the local network. Its other phones lose it on the old relay and look on the other relays of their list (a relay added meanwhile too, `set_relays`), two failed connects per relay and way of binding (`run`); where they find it goes into their ticket (`Listener::relay_moved`). A host on its own relay puts it in its code (`mau1:<id>-<secret>?relay=<url>&token=<t>#name`); scanning it uses that relay for that host only (it does not join the list, where every host would be looked for: a code from anyone could otherwise send all the links there). Kept codes hold no token: it is in the keychain (`TicketTokens`), and codes saved with one by versions before move it there at launch. On the host, `mau relay` shows it, `mau relay set URL [--token [-]]` / `mau relay reset` change it (the running host notices within seconds); `--token` alone prompts for the token (or reads stdin), as does `MAU_RELAY_TOKEN_INPUT`, so it stays out of `ps` (`relay_target`; `--token T` still works). Pushes stay on our push server (`PUSH_URL`), which sees only sealed alerts. Ours is two relays, one to the person (one row, "Mau relay"; removing it removes both; a code names neither, one naming the second means ours): `relay.driftstatic.com` and `relay-ru.driftstatic.com` (`RELAY_FALLBACK_URL`, same token, its own pinned IP). A host on ours listens on the first; when the first has kept it out for 30 s (not turned it away: a refused token or license is no reason to leave) and the second lets it in, it moves there with the same identity, looks at the first every minute with its own key, and goes back once it answers twice in a row (`relay::Fallback`, `keep_on_ours`); never on a relay of the person's own, and nothing goes into `relay.json`. Phones look for a host on ours on both (`candidates`), ours kept side by side, where it was found first; ours to ours is no news to the app (`found_on`). A phone asking to move a host to ours leaves one on either where it is (`set_relay`), else the host takes the first of ours that lets it in. Apps from before look only on the first: they lose a host while it is on the second (as they would anyway, the first being out of reach). A host from before stays on the first, and answers nothing to `SetRelay`: the app says to update it (`MauError::Outdated`); an app from before reads only `mau1:<id>-<secret>` from a code and cannot reach a host on another relay.
- Code: `core/src/lib.rs` (`Relay`, `default_relay`, `fallback_relay`, `our_relays`, `is_default_relay`, `RELAY_PINS`, `relay_address`, `check_relay`, `reach_relay`, `relay_state`, `ticket`, `split_ticket`, `ticket_with_relay`, `bind`), `core/src/client.rs` (`candidates`, `run`, `found_on`, `move_host`, `set_relays`, `check_relay`), `core/src/proto.rs` (`Relay`, `SetRelay`), `host/src/relay.rs` (`Ours`, `Fallback`), `host/src/main.rs` (`Host`, `start`, `start_on`, `listen`, `keep_on_ours`, `relay_command`), `host/src/server.rs` (`set_relay`), `ios/App/Relays.swift` (`RelayList`, `TicketTokens`, `RelaysView`, `AddRelayView`), `ios/App/Connection.swift` (`relayMoved`, `onTicket`), `ios/App/AppModel.swift` (`hostRefs`, `moveHost`, `ticketPattern`), `ios/App/Hosts.swift`
- Protocol: `SetRelay { relay }` → `Ok` / `Err`
- Tests: lib.rs `a_ticket_carries_its_own_relay`, `a_ticket_moves_to_another_relay`, `relay_addresses`, `our_two_relays_are_one_to_the_person`, `both_relay_hosts_are_pinned`; client.rs `the_host_is_looked_for_on_each_relay_once`, `where_the_host_is_found_comes_first_and_the_app_hears_of_it`, `the_host_on_our_second_relay_is_looked_for_there_first_and_is_no_news`, `a_host_on_its_own_relay_is_looked_for_on_ours_only_if_listed`, `relays_added_later_are_looked_in_too`; relay.rs (all: `ours_are_one_place`, `the_host_leaves_the_first_only_after_it_is_out_of_reach_for_a_while`, `on_the_second_the_host_goes_back_once_the_first_answers_twice_in_a_row`, …); e2e `a_phone_moves_the_host_to_another_relay`, `the_host_falls_back_to_our_second_relay_and_returns` (two local `iroh-relay`s; skipped without the binary), `live_our_second_relay` (ignored: the network and the token); `RelaysTests` (all, `testOurSecondRelayIsOurs`); phone `MauPhoneTour/testR2_relays` (`RELAY_LOCAL=http://<Mac>:<port>`), `MauPhoneRelay` (moves a test host to a relay on the Mac and back)

### Forget host & per-host storage
Drafts, unsent messages, read marks and cached chats are kept per Mac, pruned when sessions end, wiped on Forget. Forgetting the Mac asks it to forget the phone first (`Request::Leave`, a few seconds at most; out of reach, it is forgotten all the same) and drops the phone's identity towards it and the Mac's push key: the next Mac (that one too) is paired under a new identity, so a Mac that never heard the phone leave cannot let it back in on the old one, even with an old code, and what it still seals opens nowhere. A first pairing with no Mac to go back to (after Forget, or after the app was deleted: the keychain outlives it) takes a new identity too. Another Mac's code taken as the primary pairs under a new identity kept apart (`phone-key.next`, `useNextIdentity`) while the old Mac stays linked; once the new Mac lets the phone in, it becomes the identity (`adoptNextIdentity`) and the old Mac is sent `Leave`; turned away, the old one comes back (`dropNextIdentity`). Forget during a switch tells both Macs. Every identity thrown away (Forget, a switch, a host forgotten, a stale one) leaves the relay license (`RelayLicense.release`) when its link was on our relay. Tests (MAU_TICKET) pair under an identity of their own (`phone-key.test`), so forgetting a test host on the real phone leaves the owner's Mac pairing alone. Drafts, unsent messages, the session list and the chats are files readable only while the phone is unlocked and left out of backups (`MacStorage`; versions before kept the first three in the defaults, moved at launch); one that can't be read (a locked phone woken by the watch) is neither written over nor pruned: an outbox written meanwhile goes into a file beside it, merged once it can be read.
- Code: `ios/App/MacStorage.swift`, `ios/App/PrivateFolder.swift`, `ios/App/Keychain.swift`, `ios/App/AppModel.swift` (`forget`, `pair`), `ios/App/Connection.swift` (`detach`, `connectHandingOver`, `forgetIdentity`, `useNextIdentity`, `adoptNextIdentity`), `ios/Crypt/PushKey.swift` (`forgetPrimary`)
- Tests: `MacStorageTests` (all, `testWhatYouTypedIsKeptInProtectedFiles`, `testDefaultsFromBeforeMoveIntoFiles`), `OutboxTests.testAWipedMacTakesNoLateWrites`, `HostsTests.testForgettingTheMacTakesItsIdentityAndPushKey`, `testSwitchingMacsTakesANewIdentity`, `testAStaleIdentityTowardsAHostGoes`; UI `test99_forgetTheMacRevokesThePhone` (its old code is turned away after Forget); phone `MauPhoneForget` (a test host as the only one, Debug; `testSwitchingHostsTellsTheOldOne` with a second test host, `MAU_TEST_REPAIR=1`, runs on the simulator too)

## Sessions list

### Holder tabs: grouped list
After Recent, a tab for each holder the sessions are in (`SessionInfo.backend`: Herdr, Codex, tmux, in that order; a holder with no agent sessions has no tab). A holder's tab holds only its sessions, grouped its own way: Herdr by workspace (sidebar order; the app says "workspace", as Herdr does), tmux by its session (`holder_group`, in the order tmux made them); from an older host, by Herdr space, else by folder. Waiting ones on top, their card tinted orange and saying "Waiting for an answer"; untouched 3 days fold into "Inactive"; groups fold; search within the tab. "Workspaces" picked before the tabs opens the first holder's. Settings → Sessions (only with more than one holder) hides a holder: its tab and its sessions in Recent; the last one shown can't be hidden. Paired with nothing running yet: "No agents yet", how one appears (start Claude Code or Codex in Herdr or tmux), and Start agent, which opens the New session sheet.
- Code: `ios/App/SessionsView.swift` (`groups`, `current`, `tabPicker`), `ios/App/Holders.swift`, `ios/App/SettingsView.swift` (Sessions), `ios/App/SessionList.swift`, `host/src/sessions.rs`, `host/src/tmux.rs` (`parse_panes`)
- Protocol: `WatchSessions` → `Event::Sessions` (`SessionInfo.backend/group/space/space_order/holder_group`)
- Flag: `MAU_DEMO_EMPTY=1` (debug): the demo with no sessions, for the empty state; `MAU_DEMO_TMUX=1`: two tmux sessions besides Herdr's, for the tabs
- Tests: proto.rs `holder_group_is_optional_both_ways`; tmux.rs `panes_carry_their_tmux_session`; `HoldersTests`; UI `MauDemoTests.testRecentAndWorkspaces`, `testHolderTabs`, `test1_listOpensSessionInChat`, `test15_search`, `test31_projectFolds`, `MauDemoTests.testEmptyListAfterPairing` (EN and RU), `MauDemoShots.testOlder`, `MauPhoneTour.testA_list`

### Recent tab
Sessions sorted by last message, with the time on the card; a session with a question waits on top. The first tab, on the left, and the one the app opens with (the holders' tabs follow it); the tabs are a large switch of the app's own, not the system's small segmented control.
- Code: `ios/App/SessionsView.swift` (`Tab.recent`, `isRecent`, `recentOrder`, `tabPicker`)
- Protocol: `SessionInfo.last_message_ms`
- Tests: unit `testRecentPutsQuestionsOnTop`; UI `MauDemoTests.testRecentAndWorkspaces`

### Unread
A mark on sessions with agent replies newer than your last look, here or at the Mac.
- Code: `ios/App/SessionList.swift`, `ios/App/SessionsView.swift` (`SessionCard`), `host/src/sessions.rs` (`seen_ms`)
- Protocol: `SessionInfo.last_reply_ms`, `seen_ms`
- Tests: UI `test10_unreadMark`

### Account limits line
Subscription limits (5h/7d) at the top of the list once one passes 75%, in words: "Codex has used 88% of the weekly limit · resets Mon 9:02 PM" (`LimitName.phrase`).
- Code: `ios/App/UsageViews.swift` (`LimitsLine`, `Meter`), `ios/LiveShared/LimitName.swift`, `host/src/meta.rs`
- Protocol: `Event::Usage`, `AgentUsage`, `Limit`
- Tests: meta.rs `model_names`; UI `test11_planAndMeta`

### Session actions: rename, close
From the list's context menu or settings; offered only while the host answers, failures said.
- Code: `ios/App/SessionActions.swift`, `ios/App/SessionsView.swift`, `host/src/server.rs` (`rename`), `host/src/sessions.rs`, `host/src/herdr.rs`, `host/src/tmux.rs`
- Protocol: `Rename`, `Close`
- Tests: UI `test12_renameAndClose`, `MauDemoShots.testCloseDialog`

## Chat

### Live chat from transcripts
The agent's transcript as chat items, streamed and resumable; cached on the phone; full item on demand.
- Code: `host/src/transcript/{mod,tail,discovery,claude,codex,omp}.rs`, `host/src/server.rs` (`watch`, `full_item`), `core/src/client.rs` (chat cache), `ios/App/SessionStore.swift`
- Protocol: `Watch { chat_from, chat_key }` → `Event::Chat/State/Meta/Gone`; `Item`
- Tests: tail.rs `claude_tail_incremental`, `tool_results_update_in_place`; claude.rs `claude_harness_messages`, `queued_messages_are_the_users`; codex.rs `codex_items_parse`, `codex_injected_turns`; omp.rs `omp_items_parse`; client.rs `resume_*`, `chat_cache_round_trips`; `SessionStoreTests.testMergeReplacesByIndexKeepsOrderAndStartsOverOnReset`; UI `test25_burstComesOneByOne`

### Chat rendering
Markdown prose in SF, code monospaced, tables, diffs, long text clipped with "Show all", day rows and a time per message; links ask before opening (other schemes only copy).
- Code: `ios/App/ChatView.swift`, `ios/App/ChatRows.swift`, `ios/App/ChatMarkdown.swift`, `ios/App/SafeLinks.swift`, `ios/App/Format.swift`
- Tests: `ChatMarkdownTests` (all); screen.rs `table_rules_stay`; UI `test9_noTimeUnderEachMessage` (may be stale since per-message times)

### Run a command the agent suggests
A command Claude asks you to run (`! command`, in a code span or block) gets a ▶ button that sends it as your message (a block that is only the command shows as the button alone); Claude runs it in its shell mode (queued while it works). Sent once; again only after asking. Templates (`! <command>`, `...`, `YOUR_…`), clipped messages and blocks still open get none. Claude sessions only.
- Code: `ios/App/ChatMarkdown.swift` (`RunCommand`, `RunCommands`, `MDBlock.run`), `ios/App/ChatRows.swift` (`RunButton`), `ios/App/ChatView.swift` (`runs`, `commands`), `ios/App/SessionStore.swift` (`ran`), `ios/App/AppModel.swift` (`send`, input `.run`)
- Protocol: `Send` (no change)
- Tests: `ChatMarkdownTests.testCommandsToRunAreTheBangOnes`, `testMessagesFindTheirCommands`, `testACutMessageOffersNoCommandFromItsOpenBlock`; UI `MauDemoTests.testRunCommandAndCopy`, `MauPhoneTour.testR_runCommand`

### Copy a message
A long press on any message (yours or the agent's) copies all of it as it reads (Markdown without its marks), or opens it to select a part; in place of selecting a paragraph at a time.
- Code: `ios/App/ChatRows.swift` (`MessageMenu`, `SelectTextSheet`), `ios/App/ChatMarkdown.swift` (`Markdown.plain`, `selectsText`)
- Tests: `ChatMarkdownTests.testCopiedMessagesReadAsShown`; UI `MauDemoTests.testRunCommandAndCopy`, `MauPhoneTour.testR_runCommand`

### Scroll behaviour
Opens at the end, follows news only while at the end, keeps place while reading with a "new" pill, jump button.
- Code: `ios/App/ChatScroll.swift`, `ios/App/ChatView.swift`
- Flag: `MAU_DEMO_LONG`, `MAU_DEMO_ITEMS*`, `MAU_TRACE=1` (`ios/App/Trace.swift`)
- Tests: UI `test8_opensAtBottomAndJumps`, `test22`–`test24`, `test32`–`test34`, `testZ_down`, `testZ_sideways`, `testZ_walk`; `MauDemoShots.testScrollWalk`; `MauPhoneTests.testRealChats`

### Tool steps
Tool calls as steps with state, command descriptions and clipped output; consecutive steps fold into blocks.
- Code: `ios/App/ChatRows.swift`, `ios/App/SessionStore.swift` (`Block`), `host/src/transcript/*`
- Protocol: `ChatItem.tool`, `Tool`, `ToolState`, `Item`
- Tests: `SessionStoreTests.testBlocksFoldStepsAndAreMadeOncePerChange`; transcript/mod.rs `edit_detail_is_a_diff`

### Subagents
A card in the chat opens the subagent's own chat (Claude and Codex).
- Code: `ios/App/ChatRows.swift`, `ios/App/ChatView.swift`, `host/src/server.rs` (`<id>#<agent>` watch)
- Protocol: `Tool.agent`, `Watch { id: "<session>#<agent>" }`
- Tests: tail.rs `codex_subagent`; UI `test17_subagent`

### Recap
Claude's "while you were away" recap shown as its own row.
- Code: `ios/App/ChatRows.swift`, `host/src/transcript/claude.rs`
- Protocol: `Role::Recap`
- Tests: claude.rs `claude_recap`; UI `test18_recap`

### Pictures the agent mentions
Images at absolute paths in messages shown under them; tap for full screen. The first 8 of a message load by themselves; the rest show "Tap to load" (a copy from before shows anyway).
- Code: `ios/App/RemoteImages.swift`, `host/src/server.rs` (`image_roots`, `image_path`)
- Protocol: `Image { path }`
- Tests: server.rs `pictures_only_from_where_agents_work`, `mentions_across_reads`; `HardeningTests.testOnlyTheFirstPicturesLoadByThemselves`; UI `test19_remoteImage`

### Header & session settings
Title with model, Claude's mode and context %. The title is the session's menu (a chevron, as in Notes): Show files, Session settings; the settings sheet switches Claude's permission mode and the model mid-session: Claude's four by `/model`, Codex's list by `/model <slug>`, Oh My Pi's catalog by `/switch <selector>`, the lists from the session's own computer; the effort for all three (`/effort`, Codex's `/model --reasoning=`; Oh My Pi says in its terminal when its model lacks a level); Codex's and Oh My Pi's not while the agent works. A long title ends in "…" before the back button.
- Code: `ios/App/SessionHeader.swift` (`ClaudeMode`), `ios/App/SessionSettings.swift`, `ios/App/ModelList.swift`, `ios/App/AppModel.swift` (`agentModels(for:)`), `host/src/meta.rs`, `host/src/server.rs` (`set_mode`), `host/src/agent_models.rs`, `host/src/agent.rs` (`OMP` commands)
- Protocol: `Event::Meta` (`Meta.model/context_pct/mode`), `SetMode`
- Tests: codex.rs `codex_meta`; UI `test11_planAndMeta`, `test28_mode`, `MauDemoTests.testWorkingSaysItsOwnWordsAndTheTitleFits`, `MauDemoTests.testSessionModelCodex`, `SessionModelTests` (with `testEffortCommand`), `MauPhoneTour.testE_sandboxCodex`, `testI_omp`

### Plan card
The agent's plan/todos above the composer; tap for all steps. While the agent works the plan is part of the working line (its step under "Working…", the steps on a tap), not a card of its own.
- Code: `ios/App/PlanCard.swift`, `host/src/transcript/claude.rs`, `host/src/transcript/codex.rs`
- Protocol: `Meta.plan`, `PlanStep`
- Tests: claude.rs `claude_todos_and_tasks`; UI `test11_planAndMeta`, `MauDemoTests.testWaitingCardAndThePlanInTheWorkingLine`

### Status card: working, Stop, background tasks
"Working…" in our own words (the agent's status line, English and changing every second, is not shown; the watch says the same), the one Stop button, background commands/watchers with live output. Send, an answer and Stop give a light tap you feel (`ios/App/Haptic.swift`).
- Code: `ios/App/StatusCard.swift`, `ios/App/TaskOutputView.swift`, `ios/App/Loader.swift`, `host/src/meta.rs`, `host/src/screen.rs` (activity)
- Protocol: `Event::State.activity`, `Meta.background`, `BgTask`, `TaskOutput`, `Key { "Escape" }`
- Tests: claude.rs `claude_background_tasks`; meta.rs `task_output_only_claudes_own`; screen.rs `working`, `activity_line`; UI `test7_stopInterrupts`, `test20_background`, `MauDemoTests.testWorkingSaysItsOwnWordsAndTheTitleFits`, `MauPhoneTour.testN4_stopClaude`

### Changed files this turn
"N files changed" card above the composer; tap lists files with diffs.
- Code: `ios/App/ChangesView.swift`
- Protocol: `Tool.files`
- Tests: claude.rs `edits_name_their_file`; codex.rs `codex_new_file_reads_as_added_lines`; UI `test29_changes`

## Composer & sending

### Outbox: messages never lost
A sent message shows at once, retries until the Mac confirms, fails with Retry; refused if older than 5 min. A "Sent" one the chat passes by (a message the Mac took after it shows first, or one typed at the Mac well after it) or never shows within 15 minutes while the agent is not working says "It didn't reach the chat." with Retry, Edit and Delete; a copy that still comes takes its place, as does one that went in together with others (queued ones taken at once, or one an older host joined to a prompt Claude put back after Stop). Before typing a message the host empties the agent's input box (Ctrl+U, two per row on screen), where Claude Code puts a prompt back after Stop and Oh My Pi the messages queued for the stopped turn: the message goes as itself, not joined to that text (Codex leaves its composer empty). "Send now" pushes a message queued while Claude works. A message belongs to its session, not just to its id: Herdr gives a closed pane's id to the next pane, so each message notes the session's `instance` (Herdr's terminal id, kept across a Herdr restart for the same conversation; the pane's process in tmux), and what an earlier session left unsent goes when another session shows up under the id, or when the phone starts a new one there (a list still showing the one before is ignored). Messages not yet marked become the listed session's.
- Code: `ios/App/SessionStore.swift` (`Outgoing`, `belongs`, `startedAnew`, `unseen`), `ios/App/SessionList.swift` (`set`, `store`), `ios/App/AppModel.swift` (`send`, `sendNow`, `newSession`), `core/src/client.rs`, `host/src/server.rs` (`Attempts`, `once`, `clear_input`), `host/src/agent.rs` (`input_box`, `clear_input_keys`), `host/src/sessions.rs` (`herdr_instance`, `kill_rows`)
- Protocol: `Send { msg_id, age_ms }`, `SEND_MAX_AGE_MS`, `Key { "SendNow" }`, `SessionInfo.instance` (optional)
- Tests: `OutboxTests` (all, `testAnEarlierSessionsOutboxStaysOutOfANewOne`, `testANewSessionFromThePhoneIgnoresTheListOfTheOneBefore`), proto.rs `session_instance_is_optional_both_ways`, sessions.rs `a_herdr_session_keeps_its_instance_across_a_herdr_restart`, `SessionStoreTests.testMessage*`, `testQueuedMessagesTakeTheirOwnPlaces`, `testAMessageJoinedToAnotherIsTakenByThatCopy`, `testAMessagePassedByALaterOneSaysSo`, `testAMessageNeverSeenForAQuarterOfAnHourSaysSo`; UI `test7_stopInterrupts` (a message after Stop); agent.rs `a_stopped_prompt_in_the_box_is_cleared_row_by_row`, e2e.rs `e2e_tmux_fake_agent` (Stop, then a message), `live_stop_then_send` (real Claude or Oh My Pi in Herdr, ignored); client.rs `a_send_without_connection_gives_up_at_its_deadline`; server.rs `a_retry_waits_for_the_first_try_and_redoes_a_failed_one`; UI `test2_sendEchoes`, `test5_sentMessageStaysVisible`, `test6_queuedWhileWorking`, `test21_sendNow`

### Composer suggestions (/ and @)
"/" lists the agent's commands and skills, "@" the project's files.
- Code: `host/src/complete.rs`, `ios/App/SessionView.swift`, `ios/App/AppModel.swift` (`complete`)
- Protocol: `Complete` → `Completions`
- Tests: complete.rs `slash_and_files`, `the_walk_does_not_follow_links`, `the_walk_stops_somewhere`, `one_listing_at_a_time`; UI `test27_suggestions`

### Photo & file attachments
Paperclip attaches photos/files; the Mac saves them under its uploads folder and the message names the path.
- Code: `ios/App/Uploads.swift`, `ios/App/SessionView.swift`, `host/src/server.rs` (`upload`), `host/src/paths.rs`
- Protocol: `Upload` → `Uploaded`, `MAX_UPLOAD`
- Flag: `MAU_TEST_PHOTO`, `MAU_UPLOADS_DIR`
- Tests: server.rs `uploads_never_share_a_name`; paths.rs `old_uploads_go`; `OutboxTests.testPhotosOfUnsentMessagesAreKept`; UI `test13_photo`, `test16_attachMenu`, `MauPhoneTour.testN1_photo`

## Answering agents

### Numbered choices & approvals
Questions read off the screen (or hooks) show as a card with the agent's options (a "No…" in red, without a fill; the change asked about one code line to a line, wider ones scroll sideways, removed and added lines shaded); a stale answer is ignored. Where Claude's hooks run, only they, a permission prompt whose hook still waits (`asks_waiting`) or the transcript's question make it "blocked": other choices on its screen are a command's output, not a question (`hooks::status`); Codex's and hookless sessions' screens still count. Claude's permission prompts are answered through its waiting PreToolUse hook, not keys.
- Code: `host/src/screen.rs`, `host/src/hooks.rs`, `host/src/server.rs`, `ios/App/SessionView.swift`, `ios/App/AppModel.swift` (`answer`)
- Protocol: `Event::State { choices, question }`, `Answer { key, question }`
- Tests: screen.rs `claude_permission_dialog*`, `codex_approval`, `trust_dialog_is_a_question`, `numbered_list_without_cursor_is_not_a_question`, `choice_keys`; hooks.rs `the_phone_answers_a_permission_prompt_through_its_waiting_hook`, `decisions_claude_reads`, `hooks_decide_unless_codex_shows_a_prompt`; server.rs `the_cursor_walks_only_to_a_row_there_is`; UI `test3_choicesAnswer`, `MauPhoneTour.testN5_askedWhileAway`

### Question forms (Claude, Codex, Oh My Pi)
Multi-question forms with single/multiple picks or own text, one question at a time.
- Code: `ios/App/FormCard.swift`, `host/src/agent.rs` (form answering per agent), `host/src/transcript/{claude,codex,omp}.rs`
- Protocol: `Event::State.form`, `QuestionForm`, `AnswerForm`
- Flag: `MAU_DEMO_FORM=1`
- Tests: claude.rs `question_form_pending_until_answered`; codex.rs `codex_async_question`; omp.rs `omp_ask_is_a_form_until_answered`; UI `test14_questionForm`, `MauPhoneTour.testO_answerForm`, `testF_form`, `testH_codexEditAndAsk`, `testI_omp`

## New session

### New session sheet
Pick agent, any folder on the Mac, Herdr space, model and a first prompt; retries never start two. Folders, models, spaces and past conversations load side by side, each section filling as it arrives. Under Herdr the host watches the agent come to the front of its pane (`pane.process_info`): a shell that asked something as it started takes the first letter Herdr types (oh-my-zsh's update question, which the agent's pane is opened without) and says "command not found: odex", so the command is typed again, quoted for that shell; one that still does not run closes its pane and is an error with what the shell said, kept for the request's retries, not a session.
- Code: `ios/App/NewSessionView.swift`, `ios/App/ModelList.swift`, `ios/App/AppModel.swift` (`newSession`), `host/src/server.rs`, `host/src/agent_models.rs`, `host/src/herdr.rs` (`start_in`, `launched`, `shell_env`), `host/src/tmux.rs`, `host/src/transcript/discovery.rs`
- Protocol: `NewSession { token, space, model }` → `Created`; `Folders`, `Dir`, `Spaces`, `AgentModels`
- Tests: server.rs `prompts_are_never_options`, `dir_lists_visible_folders_only`; herdr.rs (all); agent_models.rs (all); discovery.rs `omp_new_session_does_not_take_an_old_one`; UI `test4_newSessionListsFolders`, `test4b_newSessionOtherFolder`, `test26_newSessionShowsFirstMessage`, `test36_chooseOtherFolder`, `MauDemoTests.testNewSessionSpace`, `testNewSessionLoadsAtOnce`, `testNewSessionModel`, `MauLiveTests.testNewSessionFirstMessage`, `MauPhoneTour.testB_newSessionSheet`, `testB2_chooseFolder`, `testE_sandboxCodex`, `testG_codexDeep`

### Continue a past conversation
Resume a Claude or Codex conversation no pane runs now.
- Code: `ios/App/NewSessionView.swift`, `host/src/server.rs` (`recent`), `host/src/agent.rs`
- Protocol: `Recent` → `PastSession`; `NewSession { resume }`
- Tests: agent.rs `only_a_session_id_resumes`; UI `test30_resume`, `MauPhoneTour.testN3_continue`

## Files

### Files the agents made
Reports, pages, PDFs an agent wrote or named open on the phone (Markdown, web, text, Quick Look), share out. A web page runs its scripts but loads nothing from the web (a content rule list lets only `file:`, `data:`, `blob:`, `about:` through; WebRTC is taken out of its frames; DNS prefetch hints are not covered) until the globe button asks for it, and goes by itself (a script, a form, a refresh, a frame) only to files in its own folder; a tapped link asks first.
- Code: `ios/App/AgentFiles.swift` (`FileCards`, `SessionFilesView`), `ios/App/FileViewer.swift`, `host/src/files.rs`, `core/src/client.rs` (`fetch_agent_file`: no more than `AGENT_FILE_MAX`, the host's `files::MAX`)
- Protocol: `FileInfo`, `File { have }` → `RemoteFile`
- Tests: `AgentFilesTests` (all), `HardeningTests.testAWebPageStaysInItsFolder`, `testTheRuleAgainstTheWebCompiles`; files.rs `only_files_the_agent_named_and_no_secrets`; client.rs `an_agent_file_is_no_bigger_than_the_host_hands_out`; UI `MauDemoTests.testAgentFiles`, `MauPhoneTour.testP_agentFiles`

## Notifications & Live Activity

### Sealed push notifications
"Done"/"needs you" alerts, only for turns started from the phone (questions always); sealed with a per-Mac key so relay and Apple see ciphertext.
- Code: `host/src/push.rs`, `host/src/seal.rs`, `ios/Crypt/PushKey.swift`, `ios/Notify/NotificationService.swift`, `ios/App/Connection.swift`, `ios/App/Backend.swift` (`PushEnvironment`)
- Protocol: `RegisterPush { token, env, key }`
- Tests: push.rs `alerts_are_sealed`, `only_turns_from_the_phone_notify`, `the_same_question_notifies_once`, `forgetting_*`, `a_forgotten_phone_gets_no_push`, `requests_are_signed`; seal.rs `round_trip`; `NotificationRoutingTests` (all)

### Answer & reply from a notification
Question notifications carry the agent's choices as buttons; "done" takes a text reply. Both ask for the phone to be unlocked first (`.authenticationRequired`): nobody answers an agent from a locked phone.
- Code: `ios/Notify/NotificationService.swift`, `ios/App/MauApp.swift` (`AppDelegate`), `ios/App/AppModel.swift` (`answerFromNotification`, `replyFromNotification`)
- Protocol: `Answer { question }`, `Send`
- Tests: UI `MauPhoneTour.testN6_replyFromNotification`

### Live Activity
Lock Screen / Dynamic Island / watch Smart Stack: who works, who waits, limits; driven by push via a per-phone broadcast channel; tap opens the session.
- Code: `host/src/push.rs` (`Row`), `ios/Live/MauLive.swift`, `ios/LiveShared/{LiveViews,MauAttributes,LiveLink,Palette}.swift`, `ios/App/LiveTokens.swift`
- Protocol: `RegisterLive { start }`
- Flag: `MAU_DEMO_LIVE=1`, `MAU_DEMO_LIVE_VIEW`
- Tests: push.rs `live_*`, `a_token_from_the_other_environment_still_gets_through`; `LiveLinkTests`; `NotificationRoutingTests.testLiveActivityShowsNoPlainText`; UI `MauPhoneTour.testL_liveActivity`, `testL2_liveWhileAway`; the store's lock screen slide `MauReadmeShots.testZLockScreen` (the demo's rows sealed with `PushKey.demoSeal`)

## Watch

### Watch app
Sessions (waiting first), their chats with every message whole (the newest that fit in 48 KB), limits; answer a question, reply by voice (a small button under the chat; the take goes straight away, tried again for a minute, with a file as a backup at once: "Open Mau on iPhone" only after 15 s); Double Tap presses each screen's main action. Opens on the list the phone left (application context), then asks; one line says how the phone and its host stand (connecting, iPhone away after two misses, no Mac, not paired) and how old the list is when it may be behind; a choice shows a spinner and locks the others until it lands; a chat the phone is still loading shows a spinner (only while its news can come: the phone waits up to 3 s for it, the watch asks every second for 15 s).
- Code: `ios/Watch/MauWatchApp.swift` (`StatusLine`), `ios/Watch/WatchModel.swift` (the spoken reply), `ios/Watch/DemoPhone.swift` (Debug), `ios/WatchShared/WatchBrowser.swift` (list, chats, answers), `ios/WatchShared/WatchPhone.swift` + `ios/Watch/ConnectivityPhone.swift` (the phone, faked in tests), `ios/WatchShared/TakeDelivery.swift` (a take to the phone), `ios/WatchShared/WatchMessage.swift`, `ios/WatchShared/WatchReach.swift`, `ios/App/WatchLink.swift` (`list`, `macLink`, `respond`, `startPublishing`)
- Protocol: WatchConnectivity (`WatchMessage`, `WatchSessions` with optional `link`/`at`, `WatchChat`; the list also as the application context); phone side uses `Send`/`Answer`
- Flag: `MAU_DEMO_PHONE=fine|away|unpaired|lost` (Debug: a demo phone), `MAU_DEMO_OPEN=<session>`
- Tests: `WatchMessageTests` (`testAnAnswerCarriesItsQuestionAndAReplyItsSession`, `testAListFromAnOlderPhoneStillReadsAndANewLinkDoesNotBreakIt`, `testTheWatchSaysThePhoneIsAwayOnlyAfterItMissedTwice`, `testWhatThePhoneSaysAndAMissingAppShowAtOnce`, `testThePhonesLinkToTheMacIsSaidWhenItIsNotFine`, `testThePhoneReportsItsLinkAsItsOwnListDoes`, `testAChatFromAnOlderPhoneReadsAndOneStillLoadingSaysSo`, `testAChatIsLoadingOnlyWhileItsNewsCanCome`); `WatchBrowserTests` (the watch's model against `FakePhone`: the list left, two misses, superseded asks, answers locked, late and failed); `WatchLinkTests` (the phone's answers with `FakeBackend`, long messages whole); `TakeDeliveryTests` (straight away and a file, tries again, waiting said once); UI `MauWatchUITests` (`scripts/test-watch`, against `DemoPhone`: list, phone away, unpaired, Mac lost, a chat loading, an answer, a long message whole)

## Voice

### Dictation
Record in the composer; transcribe with Whisper on the phone (WhisperKit, the default unless an OpenRouter key was already there), on the computer of the session dictated into ("Dictation on the computer": Settings → Voice → On computer; the phone's model controls go), or OpenRouter with your key; sends at once by default. On the computer the composer says "Getting the speech model ready on your computer… 42%" while that computer downloads its model, then "Transcribing…"; a host from before is "Update Mau on your computer: run the install command again." (`Outdated`), its refusals are said as it words them. Cancel drops the take and stops it on the computer too (within a few seconds: at the host's next news), so the next take does not wait for it: UniFFI's Swift async calls do not pass a Task's cancellation on to the core, so `AppModel.transcribe` hands the core a `CancelToken` and cancels it when its Task is cancelled. One recording at a time (one microphone), but a take transcribes in the background: leave the session and dictate in another, and the first one's text is sent to its own session when it is ready (or left in its draft when dictations wait for edits). Leaving a session while still recording drops that recording. Whisper on the phone takes the takes one after another, the computer and OpenRouter side by side (a computer reads its own in turn). The watch's replies go to the session's computer too when it is chosen, also with the phone in the background (`WatchLink.engine`); a reply the watch was told failed (the phone's background time ran out) is not sent later. Opt-in "Keep recordings" sends takes and text to the Mac for training. OpenRouter says under its settings that recordings go to OpenRouter and the model's provider, never to Mau's servers, and choosing it the first time asks first (Cancel keeps Whisper; a phone that already had a key counts as agreed).
- Code: `ios/App/Voice.swift` (`Dictation`: `jobs`, `Take`, `transcribe`, `preparing`, `deliver`; `VoiceSettings`, `TakeNews`, `OpenRouter`, `KeptDictations`, `FakeSpeech`), `ios/App/AppModel.swift` (`dictated`, `transcribe`: its `CancelToken`), `ios/App/Backend.swift` (`transcribe`, routed by `HostID`), `ios/App/Demo.swift` (`transcribe`), `ios/App/WatchLink.swift` (`transcribe`), `ios/App/VoiceSettingsView.swift`, `ios/App/SessionView.swift` (`Composer`, `RecordingBar`), `host/src/server.rs` (`keep_dictation`)
- Protocol: `Dictation` (kept recordings)
- Flag: `MAU_DEMO_DICTATION`, `MAU_FAKE_DICTATION="<text>|<seconds>[|<ready>]"` (UI tests: no microphone, a set text; on the computer the demo's gets its model ready for `ready` seconds, a real one is sent the text in the phone's voice), `MAU_TRANSCRIBE_FILE`, `MAU_DICTATIONS_DIR`, `MAU_VOICE_FRESH=1` (Debug: OpenRouter never agreed to)
- Tests: `DictationTests` (all: `testTheComputerOfTheSessionReadsItsTake`, `testTheComputerGettingReadyIsShown`, `testTheComputersFailuresInWords`, `testNoComputerNoTake`, `testCancelStopsTheTakeOnTheComputer`…); UI `MauDemoTests.testDictationGoesOnInAnotherSession`, `testVoiceAsksBeforeOpenRouter`, `testDictationOnTheComputer`, `MauDemoShots.testDictationShots`, `MauPhoneTour.testR3_storeNotes`, `MauPhoneTour.testN8_dictateOnComputer` (Debug: a spoken take read by the real computer)

### Dictation on the computer
The app records and sends the take (16 kHz mono 16-bit WAV, at most 10 minutes) over the Mau link to the computer of the session it is for; the host reads it with its own Whisper and answers with the text and the language. whisper.cpp runs inside the host (`whisper-rs`, pinned): Metal on a Mac, the CPU on Linux (up to 8 threads). The model is the pinned `ggml-large-v3-turbo-q8_0` (874 MB) from "Speech model via the Mac", downloaded on the first take into the models folder; until it is there (or checked, after a restart) the phone hears `Preparing` with the bytes so far every 3 s, and `Transcribing` every 3 s otherwise, from while the take still arrives (the phone listens while it sends, so a slow upload is not silence; a take that stops arriving for 30 s is given up). A download that fails is said even when another request for the model heard of it first (`Models::attempt`). Loaded for the first take (about half a second from a warm disk), let go after 10 idle minutes; one take at a time, in turn. Greedy, flash attention, the encoder's window cut to the take (as Android's spike: 50 frames a second and 64, never under 512); takes over 30 s keep timestamps so the 30 s windows meet without losing words. One phone language: the take is read in it unless Whisper is clearly sure of another (60 % for it, under 20 % for the phone's) from the first 10 s of a take of 3 s or more (a phone set to one language is often spoken to in another; the owner's call); silence and short takes stay with the phone's, whose made-up phrases the host knows. No phone language: the likeliest of all. Several: Whisper guesses among them only (a tie goes to the more preferred). On the phone itself (WhisperKit on iOS) a single language is still forced. The core turns BCP 47 tags into Whisper's codes (`iw`→`he`, `nb`→`no`, `fil`→`tl`, `jv`→`jw`); the host passes only two or three small letters to whisper.cpp. What Whisper makes up on silence ("Продолжение следует", "Thank you for watching"…) is dropped on the host, with the same list as the apps. A phone that gives up (cancels, goes away) stops the take, also while it waits its turn: the core drops the stream when the call is dropped (Android's coroutines) or its `CancelToken` is cancelled (the iPhone, whose Swift calls are never dropped half way), and the host's next news (every 3 s) finds the phone gone; not yet a watch reply the phone gives up on (KNOWN-ISSUES.md). The take stays in memory and is never written down; neither it nor the text is logged (whisper.cpp's log is silenced); Keep recordings still goes through `Dictation`. A host from before answers nothing: the core says `Outdated`; news a newer host may add is passed over. ggml is built for set CPU instructions, not the building Mac's (`host/ggml.cmake`): ARMv8.2 with dot product on every Apple-silicon Mac and arm64 Linux, AVX2 (x86-64-v3) on x86_64; a processor without them is told "too old for speech" instead of crashing. C code targets macOS 11 like Rust's (`MACOSX_DEPLOYMENT_TARGET` in `.cargo/config.toml`), so the Metal code's `@available` checks run on the Mac itself (`host/build.rs` links compiler-rt for them).
Measured on an M5 Pro (`say` clips, phone languages ru+en): load 0.5 s (5.7 s from a cold disk); a 9 s take 0.3 s, a 28 s take 0.7 s, a 71 s take 1.8 s; words wrong 3 % (en), 6–9 % (ru), mostly the voice's. On the CPU alone (8 threads, a busy Mac): 2.4 s for 9 s, 8 s for 28 s. Linux arm64 in Docker (10 cores, Ubuntu 20.04): 1.5 s for 9 s.
- Code: `host/src/speech.rs` (`Speech`, `MODEL`, `samples`, `choose`, `clean`, `unsupported`, `whisper`), `host/src/server.rs` (`transcribe`, `speech_model`), `core/src/client.rs` (`Mau::transcribe`, `CancelToken`, `cancellable`, `TranscribeListener`, `whisper_languages`), the apps' "Dictation" entries, `host/ggml.cmake`, `host/build.rs`, `.cargo/config.toml`, `models.rs` (`attempt`)
- Protocol: `Transcribe` → `Preparing`, `Transcribing`, `Heard` (or `Err`)
- Tests: speech.rs (all; `real_model_on_clips` ignored: a model and clips), server.rs `a_take_arrives_whole_or_not_at_all`, models.rs `a_failure_outlives_its_report`, client.rs `a_transcript_comes_after_the_hosts_news`, `a_newer_hosts_news_is_passed_over`, `a_transcribe_the_host_could_not_do`, `a_silent_host_times_out`, `a_cancelled_call_ends_and_lets_go_of_its_stream`, `a_transcribe_cancelled_before_the_computer_answers`, `transcribe_on_the_wire`, `the_phones_languages_as_whisper_reads_them`; e2e.rs `transcribe_over_link` (ignored: a local relay and the model; a take given up on and one cancelled by its token)

### Speech model via the Mac
The Mac downloads the Whisper model and the phone copies it over the Mau link with resume. The files come from a pinned commit of the Hugging Face repo, each checked against its SHA-256 written in `models.rs` (files already on the Mac are checked once per host start, before the phone may copy any; a wrong one is deleted and fetched again; a failure is reported to the phone once, and its next ask tries again). Core ML compiles each part of the model again for each new build of the app, beside the old copy, and keeps every copy in Caches. After a load, the older copies beside one this build made go (a part without one of this build's copies may be using an old one, and stays), and so does an old iOS's folder once this one's has a copy; copies a compile cut short left (`.tmp`) go before each load too (`CompiledCache`).
A second variant is whisper.cpp's large-v3 turbo in 8 bits (`ggml-large-v3-turbo-q8_0`, one 874 MB file from `ggerganov/whisper.cpp`, pinned the same way): the host's own Whisper uses it, and Android builds from before (Whisper on the phone) asked for it; each variant has its repo, commit and folder.
- Code: `host/src/models.rs` (`REVISION`, `GGML_REVISION`, `VARIANTS`), `host/src/server.rs` (`send_file`), `core/src/client.rs`, `ios/App/Voice.swift` (`CompiledCache`, `runPreparation`)
- Protocol: `Model` → `ModelInfo`, `ModelFile`
- Tests: models.rs (all: `where_each_variant_comes_from`, `an_unknown_variant_is_refused_by_name`); `CompiledCacheTests` (all); e2e.rs `model_over_link` (ignored: the real download); UI `MauLiveTests.testVoiceDownload`

## App shell

### Guide
The first launch opens on three pages before the pairing screen, one action each: what Mau is, the install command (Copy, Share to send it to the computer), Scan the code (straight to the scanner over the pairing screen). Skip on every page; "Try the demo" on the first and the last (App Review reaches the demo from the first screen). Shown once (`guideSeen` in the defaults), however it closes; a phone that had a host when the guide came counts as having seen it, so an update or a later Forget never brings it. Again from Settings → How it works, where it only shows and closes. The pairing screen after it has one button (Scan QR code), the demo and the relay's price; pasting a code is in the scanner (the system's Paste button). The words on every screen follow CONTRIBUTING.md ("Words on screen").
- Code: `ios/App/GuideView.swift`, `ios/App/AppModel.swift` (`showingGuide`, `guideAtLaunch`, `closeGuide`, `scanOnPairing`), `ios/App/RootView.swift`, `ios/App/SessionsView.swift` (menu)
- Flag: `MAU_SHOW_GUIDE=1` or `0` (Debug: the guide whether or not it was seen)
- Tests: `GuideTests` (all); UI `MauDemoTests.testGuideOnFirstLaunch`, `testGuideFromTheMenu`, `testTryTheDemoFromPairing`; `MauPhoneTour.testR4_guide`

### The cat
The app icon's cat (with whiskers since 2026-11) shows how things stand: on the first page of the guide and the pairing screen; in the list and above a question while a session waits for you (listening); reading, animated, in the list and the working line while it works; dozing off, animated, on a finished card whose reply you have not read (it nods, its ears droop, it wakes with a start; cats side by side start at different points); thinking when the list is empty; asleep on the card that says the computer stopped answering; annoyed beside a message that did not go. Light mode has its own pictures (the white parts greyer). Each moving cat is one sheet of frames per appearance (reading 144, dozing 168, 24 a second), played as a layer animation that is put back when missing (no SwiftUI body per frame), still with Reduce Motion. The animation runs on a layer of its own under the view's: a list's `prepareForReuse` strips the animations of every view in a cell, also of a card redrawn in place on screen (a session finishing in Recent), and the cat stood still there. The dozing cat is cut-out animation of the waiting cat's own layers. The pictures were made with ImageGen by editing the icon; the sources are outside the repo.
- Code: `ios/App/Cat.swift` (`Cat`, `CatImage`, `MovingCat`, `CatFrames`), `ios/App/Assets.xcassets/Cat*.imageset`, `ios/App/Assets.xcassets/AppIcon.appiconset`, `ios/Watch/Assets.xcassets/AppIcon.appiconset`, `ios/Icon/icon-1024.png`; used in `GuideView.swift`, `RootView.swift` (pairing), `SessionsView.swift` (`StatusSign`, `emptyState`, `offlineCard`), `SessionView.swift` (`QuestionCard`), `StatusCard.swift`, `ChatRows.swift` (`OutgoingBubble`)
- Flag: `MAU_DEMO_LOST=1` (the offline card)
- Tests: UI `MauDemoTests.testOfflineCardWhenTheComputerStopsAnswering`, `MauDemoTests.testWaitingCardAndThePlanInTheWorkingLine` (waiting, reading, dozing for VoiceOver), `MauUITests.test37_dozingCatMovesInRecent`, `test38_dozingCatMovesAfterMovingUp` (the card's picture changes); unit `CatTests.testTheCatKeepsTurningThroughACellReuse`; phone `MauPhoneTour.testK_dozingCatInRecent`

### Demo mode
"Try the demo" on the guide's first page and the pairing screen plays a host on the phone (Claude, Codex and Oh My Pi sessions; its sample text in English or Russian, as the app runs); also drives UI tests and screenshots.
- Code: `ios/App/Demo.swift` (`DemoBackend`), `ios/App/RootView.swift`, `ios/App/SessionsView.swift` (demo banner)
- Flag: `MAU_DEMO=1` and `MAU_DEMO_*` (Debug); `MAU_DEMO_CLOCK=9:38` (the messages' time), `MAU_DEMO_PRICE=9.99` (the relay's price without the App Store)
- Tests: `MauDemoTests`, `MauDemoShots`
- App Store screenshots: `MauStoreShots` on the 6.9" simulator (1320×2868), `TEST_RUNNER_SHOT_DIR=<folder>`, `TEST_RUNNER_SHOT_LANG=ru` for Russian

### Anonymous telemetry
Typed, enumerated Aptabase events, active days, toggle in Settings; nothing personal leaves the phone.
- Code: `ios/App/Telemetry.swift`, `ios/App/SettingsView.swift` (toggle)
- Tests: `TelemetryTests`, `TelemetryActiveDayTests`

### Settings, logs & debug trace
The gear over the sessions opens Settings, an inset-grouped list: Leave the demo (in the demo), Connection (Computers, Relays), Voice, Privacy (statistics, privacy policy), Help (How it works, Send log, Verbose log), About (Licenses, version). Computers, Relays, Voice and Licenses are pages in it (`SheetOrPage`; Voice is also its own sheet from dictation). Licenses screen (bundled THIRD_PARTY_NOTICES), the privacy policy (relsett.github.io/mau, the Russian page when the app runs in Russian), share the core's log, verbose connection logging; Debug trace of events/taps to Documents/trace.txt. The app and both extensions (MauNotify, MauLive) carry a privacy manifest (`PrivacyInfo.xcprivacy`): the extensions declare the standard UserDefaults that `Crypt/PushKey.swift` reads (CA92.1).
- Code: `ios/App/SettingsView.swift` (`SettingsView`, `HostsSettings`, `SheetOrPage`), `ios/App/LicensesView.swift` (`privacyPolicyURL`), `ios/App/SessionsView.swift`, `ios/App/PrivacyInfo.xcprivacy`, `ios/Notify/PrivacyInfo.xcprivacy`, `ios/Live/PrivacyInfo.xcprivacy`, `ios/App/AppModel.swift` (`logFile`), `core/src/lib.rs` (`debug_log`, `set_debug_logging`), `ios/App/Trace.swift`, `scripts/third-party-notices`
- Flag: `MAU_TRACE=1`
- Tests: UI `MauDemoTests.testTryTheDemoFromPairing`, `MauPhoneTour.testR3_storeNotes` (the privacy item); trace used by `MauPhoneTests.testRealChats`


## Host: agents & discovery

### Session scan (tmux & Herdr)
Every second: find agent panes in tmux and Herdr, their transcripts, statuses and groups. A Herdr tab's own label (its number, "Shell", "New thread") is not a name; a label you gave the tab is.
- Code: `host/src/sessions.rs`, `host/src/tmux.rs`, `host/src/herdr.rs`, `host/src/screen.rs`, `host/src/transcript/discovery.rs`
- Flag: `MAU_NO_HERDR`, `MAU_TMUX_SOCKET`
- Tests: sessions.rs `agent_names`, `titles`, `herdr_labels`, `headless_helpers_by_their_arguments_not_the_prompt`, `hook_session_ids`; screen.rs (all); e2e.rs `e2e_tmux_fake_agent`

### Agent hooks (Claude, Codex)
Status from the agents' own hooks; `mau install` adds them without touching others'. In Herdr, which reads Claude's state itself, the hooks still say when Claude only compacts its context while it waits for you (`PreCompact` after its turn ended or after you stopped it): not working, though Herdr sees the spinner. Starting over after a compaction (`SessionStart` from `compact`) changes no state. A host update brings the new hook once `mau install` runs again.
- Code: `host/src/hooks.rs` (`herdr_status`), `host/src/sessions.rs` (`add_transcripts`), `host/src/main.rs` (`hook` subcommand)
- Flag: `MAU_CLAUDE_HOOKS`
- Tests: hooks.rs `events_become_states`, `compacting_while_waiting_is_not_working`, `codex_reports_its_state_and_its_prompts_stay_keys`, `install_keeps_other_hooks_and_replaces_ours`

### Per-agent behaviour
One place for how Claude, Codex and Oh My Pi differ (answers, resume, turn end, "/" commands); a new agent is a new `Kind`.
- Code: `host/src/agent.rs`, `host/src/transcript/{claude,codex,omp}.rs`
- Tests: agent.rs `only_a_session_id_resumes`; codex.rs `a_turn_that_ends_says_when`

### Model, context & limits
Read from transcripts and Claude's status-line capture.
- Code: `host/src/meta.rs`
- Flag: `MAU_CLAUDE_STATUS`
- Tests: meta.rs `model_names`, `task_output_only_claudes_own`; codex.rs `codex_meta`

### mau CLI
`mau claude|codex` starts the agent in tmux (or in place); `pair`, `phones`, `forget`, `relay` (see Relays), `install`/`uninstall` (launchd on the Mac, a systemd user unit on Linux).
- Code: `host/src/main.rs`, `host/src/launch.rs`, `host/src/pairing.rs`, `host/src/service.rs`
- Tests: launch.rs `names`; service.rs `unit_runs_the_binary_with_the_agents_path`

### Linux host
mau-host on a Linux server (agents that keep running while the Mac sleeps): systemd user unit, models under the XDG data folder, open files from /proc, nobody "in front" of a session, alerts' language from `MAU_LANG`, which `install` sets from the locale it runs in, no Full Disk Access or Wi-Fi binding. Cross-built on the Mac with cargo-zigbuild (glibc 2.31+); `scripts/release-host` packs x86_64 and arm64 next to the Mac's, and `scripts/install.sh` installs the right one (signature-checked, lingering on).
- Code: `scripts/install.sh`, `scripts/release-host`, `host/src/service.rs`, `host/src/sessions.rs` (`user_active`, `open_files`), `host/src/paths.rs` (`models_dir`), `host/src/push.rs` (`prefers_russian`), `host/src/meta.rs` (`claude_tmp`), `host/src/launch.rs` (`login_shell`), `host/src/files.rs` (`full_disk_access`), `host/src/main.rs` (`physical_ipv4`)
- Flag: `MAU_LANG`
- Tests: service.rs `unit_runs_the_binary_with_the_agents_path`, `unit_paths_stay_one_value`; sessions.rs `codex_thread_is_its_oldest_open_rollout`; the host's unit tests pass on Linux too (`cargo test -p mau-host -- --skip e2e::` there)

### Config folder & privacy
Everything under ~/.config/mau, 0700/0600, cross-process lock on phones.json.
- Code: `host/src/paths.rs`, `host/src/pairing.rs`
- Flag: `MAU_CONFIG_DIR`
- Tests: paths.rs `private_files_and_folders`; pairing.rs `another_process_waits_for_the_lock`; server.rs `the_first_frame_is_small`

## Infra

### Relay license: 14 free days, then lifetime
Our relay is free for 14 days from a device's first connection (`trialLength`; the app, the listing and the privacy policy must say the same), then takes a one-time in-app purchase; your own relay is always free. The relay asks mau-push about each device (iroh-relay `access.http`); the phone sends its App Store transaction (verified up to Apple's root) and names its hosts, which join its license (at most 20 devices; one unseen for a month makes way, a year drops off). A key the phone throws away (Forget, another Mac, a host forgotten) asks to leave its license, signed by that key (`"release": true`), so the next key has its place. Sandbox purchases (TestFlight, App Review) last 30 days; a refunded transaction ends its license for good (the purchase is kept as refunded, so its earlier transaction cannot bring it back); a transaction signed after the refund without a revocation (Apple took it back) licenses again; refunds are learnt only from a phone that sends the revoked transaction. New devices are noted at most `newEndpointsMinute` (20) a minute at the relay and one that cannot be noted is refused (when enforced), so fresh keys never ride free; a phone's license request notes it and the hosts it names on a budget per address (`notedPerAddressHour`), so a flood at the relay does not keep them out; a full store forgets unlicensed devices past their trial, seen least lately first (20 a minute for 14 days stays under `maxEndpoints`, `TestEndpointLimitsFit`). Not enforced yet (`MAU_RELAY_ENFORCE=0`), and the relay does not ask yet: both flip once the app with the purchase is out, the relay's question first and enforcement after the active devices are noted (at 20 a minute, plus the license requests), or they are refused until then.
In the app: Relays has a "Mau relay" part (where the phone stands, buy, restore, and "Use your own relay for free"); the trial's last day puts one closable line above the list; once the trial is over and enforced, a sheet offers the three ways on, the free one first, once a launch. Nothing shows for a phone whose hosts are all on relays of their own. The pairing screen says it before the first connection (see Pairing by QR). A purchase or restore the App Store verified shows "Bought" at once, with no error, even when the server can't be asked (the demo, App Review, no host on our relay yet, no answer): its signed transaction is kept (`unsent`) and goes with the next ask that has a key. At launch the App Store's entitlement shows as bought until the server answers. This is display only: the relay lets a phone through on the server's word. The demo's relay screen says the trial has not started ("Free for 14 days").
- Code: `push/license.go`, `push/state.go` (`admit`, `note`, `roomLocked`, `bind`, `release`, `standing`), `push/apple-root-ca-g3.pem`, `push/mau-push.service`; `ios/App/RelayLicense.swift` (StoreKit 2, signed requests, `Phase`, `take`, `unsent`, `bought`), `ios/App/RelayLicenseViews.swift`, `ios/App/Relays.swift`, `ios/App/SessionsView.swift` (line, sheet), `ios/App/AppModel.swift` (`usesOurRelay`, `licenseIdentity`)
- Protocol: `POST /mau-push/v1/license`, signed by the phone's key like a host's sends; product `com.relsett.mau.relay` (non-consumable)
- Flag: `MAU_DEMO_LICENSE=trial|lastday|over|licensed`, `MAU_DEMO_FRESH=1` (debug)
- Tests: `push/license_test.go` (`TestVerifyTransaction`, `TestRelayTrialThenLicense`, `TestLicenseRefusesWrongPurchases`, `TestLicenseCoversALimitedNumberOfDevices`, `TestARefundEndsTheLicense`, `TestNewRelayDevicesAreNotedSlowly`, `TestAFullStoreForgetsDevicesPastTheirTrial`, `TestALicenseRequestNotesThePhoneAndItsHosts`, `TestAReleasedKeyFreesItsPlace`, `TestEndpointLimitsFit`, …); `RelayLicenseTests` (signing matches the server, phases, `testAReleaseIsSignedWithTheKeyThatGoes`); `RelayPurchaseTests` (bought with no one to ask, kept across launches, a purchase in the demo through StoreKit's test session `ios/Tests/Relay.storekit`, the demo's standing); UI `MauRelayLicenseTests` (offer, last-day line, licensed, `testDemoRelayScreen`), `MauDemoTests.testTryTheDemoFromPairing` (the price line, the demo's relay screen), `MauPhoneTour.testR3_storeNotes`

### Push server (mau-push)
Go server turning signed per-Mac requests into APNs alerts and Live Activity broadcasts; per-Mac/per-address limits (IPv6 by /64 and /48), counted before a request's nonce is kept; a full nonce store drops the oldest; requests dated before the process started are refused; a Live Activity's aps passes an allowlist (a row id of another shape goes out as a digest); only channels it made or found at Apple can be broadcast on; channels kept bounded. state.json is written from a snapshot, outside the lock. The units run with systemd's sandboxing (`push/mau-push.service`, `relay/mau-relay.service`).
- Code: `push/main.go`, `push/state.go`, `push/deploy`, `push/mau-push.service`, `push/go.mod` (toolchain)
- Tests: `push/main_test.go` (`TestSignature`, `TestRateLimit*`, `TestNonceFlood`, `TestReplaysDoNotUseTheBudget`, `TestRequestsFromBeforeStart`, `TestIPv6Slash48`, `TestLiveActivity`, `TestLiveAPSAllowlist`, `TestChannel*`, `TestBroadcast`, `TestRefusedBroadcastNotesNothing`, `TestGarbageCollection`, `TestSaveWritesASnapshot`, …)

### iroh relay
Our relay behind Caddy with an access token, per-client rate caps, at most 4096 clients, and at most 64 connections to 443 per IPv4 address or IPv6 /64 (nftables, `relay/mau-relay.nft`; Caddy refuses CONNECT tunnels to the relay). Our second relay (`relay-ru.driftstatic.com`, see Relays) is the same `iroh-relay`, config and token on a server shared with other sites (`relay/deploy-ru`, `MAU_RELAY_ONLY=1`): its own Caddy site without push or downloads, Caddy only reloaded, no per-address limit, UDP 7842 let in by `mau-relay-udp.service`. People can use their own instead (see Relays). A build without the token builds and runs, only not on our relay (the host says so at start). Relay, push and Caddy logs live in the journal namespace `mau`, kept 14 days (the privacy policy's promise).
- Code: `relay/config.toml`, `relay/deploy`, `relay/deploy-ru`, `relay/mau-relay.*` (`.nft`, `.caddy`), `relay/mau-relay-only.caddy`, `relay/mau-relay-udp.service`, `relay/journald-mau.conf`, `relay/caddy-logs.conf`, `vendor/iroh`, `core/build.rs`, `core/src/lib.rs` (`our_token`)
- Tests: lib.rs `a_build_without_a_token_has_none_for_ours`; push.rs `requests_are_signed` (no bearer without a token); otherwise exercised by `host/src/e2e.rs`

### Host release & install
Signed, notarized `mau-host` for the Mac and Linux archives (x86_64, aarch64) with a detached `ssh-keygen -Y sign` signature each (`.tar.gz.sig`, namespace `mau-host`; the private key stays outside the repo, `~/.config/mau/host-signing-key`), published with install.sh as the GitHub release `host-v<version>` (`version` in `host/Cargo.toml`; a tag that exists stops it), marked latest: the install line takes `releases/latest/download/install.sh`, and the copy published names its own release (`TAG`), so it fetches that release's archives. The old address (`/mau/…` on our relay's domain) redirects to the latest release's files (`relay/mau-relay.caddy`). One-line installer (its body is a function called on the last line, so a download cut short runs nothing; HTTPS only, TLS 1.2+, redirects too). On Linux it refuses an archive whose signature is missing or does not check out against the public key written in it (`SIGNER`); on the Mac it checks the Developer ID. The host does not update itself: running the install line again updates it.
- Code: `scripts/release-host` (`tag_taken`), `scripts/install.sh` (`fetch`, `verify`, `SIGNER`, `REPO`, `TAG`), `relay/mau-relay.caddy` (`@dl`), `relay/caddy-site` (fills in the repository; a deploy stops while it has no release)
- Flag: `MAU_SIGN_IDENTITY`, `MAU_HOST_SIGNING_KEY`, `UPLOAD=1` (release-host); `MAU_RELEASES` (install.sh: another place laid out like GitHub's releases, for tests)
- Tests: `scripts/test-install-linux` (install.sh in a Debian container against a GitHub-like layout: the install line through `latest/download`, a copy pinned to an older release, a changed archive, another key, no signature, no ssh-keygen, an old ssh-keygen)

### Test harnesses & CI
Fake agent, simulator UI tests against a real host, UI tests on the real phone, screenshot sheets; CI runs Rust (minus e2e) and Go tests.
- Code: `scripts/fake-agent/claude`, `scripts/test-ios`, `scripts/phone-test`, `scripts/shots-sheet`, `scripts/summarize-run`, `.github/workflows/ci.yml`, `.github/workflows/cla.yml`
- Tests: `MauUITests`, `MauLiveTests`, `MauPhoneTests`, `MauPhoneTour`, `e2e_tmux_fake_agent`

### Android app: shell
The port of the phone app to Android: Kotlin and Jetpack Compose on the same `mau-core`, through UniFFI's Kotlin bindings (package `com.relsett.mau.core`; in Kotlin the text of `MauError::Rejected`/`Failed` is `text`, `core/uniffi.toml`, as `message` clashes with Throwable's). Its files follow the iOS app's so features port file by file: `AppModel` (app-scoped in `MauApplication`, one method per action, state as StateFlows), `Backend` with `LiveBackend` and `DemoBackend` (methods a later screen needs throw `NotYet`), a `Connection` per computer with `HostID` routing for the others (`ExtraHost`), `SessionList`, `MacStorage` (only the session list so far). Screens in `ui/`: Compose Navigation, Material 3 with Mau's palette in light and dark.
- Code: `scripts/build-android-core`, `scripts/test-android`, `core/uniffi.toml`, `android/app/src/main/java/com/relsett/mau/` (`AppModel.kt`, `MauApplication.kt`, `MainActivity.kt`, `Launch.kt`, `Backend.kt`, `Connection.kt`, `Hosts.kt`, `HostID.kt`, `SessionList.kt`, `MacStorage.kt`, `Format.kt`, `LinkState.kt`, `ui/Root.kt`, `ui/Theme.kt`, `ui/Common.kt`), `res/values*/strings.xml` (the iOS words, "phone" for "iPhone")
- Tests: unit `HostIDTest`, `ListTest` (`./gradlew testDebugUnitTest`); UI `DemoTest` (`scripts/test-android`)

### Android: pairing, identity & computers
Pairing as on iOS: the QR scanned with CameraX and ZXing (no Google Play services; read inverted too, for a dark terminal) or the code pasted from the scanner's one button; the trial line before the first pairing (our relay free for 14 days, your own always free; no purchase, as Android has no way to make it yet); "Try the demo". A new computer replaces the primary only once it lets the phone in (30 s, else "didn't answer"); refused or not a code, the pairing screen says why in one line. Settings → Computers lists the primary and the others: rename, forget (asked to forget the phone first), add one (connecting, connected, or why not). The phone's identity per computer (`phone-key`, `phone-key.next` while switching, `phone-key.<16 hex>` per other computer, `phone-key.test` for a test's `MAU_TICKET`/`MAU_UNPAIRED`) and the tickets are sealed with AES-GCM under an Android Keystore key, in `noBackupFilesDir`; backups are off. A new identity after Forget. Unlike the keychain, all of it goes with an uninstall, so there is no stale identity to drop.
- Code: `android/app/src/main/java/com/relsett/mau/` (`SecretStore.kt`, `HostsFile.kt`, `Tickets.kt`, `QrDecoder.kt`, `AppModel.kt` pairing and other computers, `ui/PairingScreen.kt`, `ui/ScannerScreen.kt`, `ui/SettingsScreen.kt`, `ui/ComputersScreen.kt`), `AndroidManifest.xml`, `res/xml/no_backup.xml`
- Tests: unit `SecretStoreTest`, `IdentityTest`, `HostsFileTest`, `TicketsTest`, `QrDecoderTest`; UI `PairingTest`, `ComputersTest` (computers that are nowhere: rename, add and cancel, forget); pairing with a real host checked by hand

### Android: sessions list
The iPhone's list ("Sessions list" above), on Android. Tabs as the app's own large switch, Recent first (the one it opens with; the choice is kept), then one per holder the sessions are in (`Holders`: Herdr, Codex, tmux, in that order; "Workspaces" picked before opens the first holder's): Recent is the last 24 hours and every question or running turn of every holder, the latest first, a question on top; a holder's tab holds only its sessions and puts "Waiting for you" (the orange card, "Waiting for an answer"), "New replies" and "Working" above its own groups (Herdr by workspace in sidebar order, tmux by its session, `holder_group`; from an older host by Herdr space, else by folder), each group folding to its header (kept) and showing its latest three with "N more", sessions untouched 3 days folded into "Inactive". Settings → Sessions (only with more than one holder, or one still hidden) hides a holder: its tab and its sessions in Recent; the last one shown can't be hidden (`ListPrefs.hidden`, shared by the list and Settings). A search field over title, folder and agent (case and accents aside). Unread: a dot and the dozing cat for a reply newer than your last look here (`markSeen` as a session opens and closes, `SeenWhileOpen`) or at the computer (`seen_ms`), kept per computer in its `MacStorage` and pruned a minute after its session ends. The limits line once one passes 75%. A long press, or a swipe to the left (Rename and Close under the card, as iOS's swipe actions; a tap puts the card back, one card open at a time), renames (empty: the agent's own name) or closes (asked first) a session, offered only while its computer answers; failures said. With several computers, a row above the list: All computers, each with its online dot, one at a time with its own empty line; other computers' cards say "<computer> · <group>". The cats from iOS: waiting, reading while working, dozing over an unread reply (still and grey when the computer is away), thinking over "No agents yet" with Start agent. The list holds still while scrolled; a session that just stopped stays with the working ones for 5 s. The connection line, the demo's card and the unpaired card as before.
- Code: `android/app/src/main/java/com/relsett/mau/ui/SessionsScreen.kt` (`TabSwitch`), `Holders.kt`, `ui/ListPrefs.kt` (tab, hidden holders, folds, computer picked; `current`), `ui/SettingsScreen.kt` (Sessions), `ui/Root.kt` (one `ListPrefs` for both), `ui/Cat.kt`, `SessionList.kt` (`groups`, `sections`, `recentOrder`, `matches`, `isUnread`, `markSeen`, `steadyStatus`, `freeze`, prune), `MacStorage.kt` (`seen`, `prune`), `AppModel.kt` (`rename`, `close`, `markSeen`, `addDemoHost`), `ui/Root.kt` (`SeenWhileOpen`), `Demo.kt` (the demo's sessions, limits, a renameable list, `server`), `res/values*/strings_list.xml`, `res/drawable*-nodpi/cat_*.png`
- Flags: `MAU_DEMO_EMPTY=1` (the empty list), `MAU_DEMO_HOSTS=1` (the demo with a second computer, "Server"), `MAU_DEMO_TMUX=1` (two tmux sessions besides Herdr's, for the tabs)
- Tests: unit `SessionListTest` (`recentPutsQuestionsOnTop`, search, sections, unread, seen per computer, prune, settling, frozen list), `ListTest`, `HoldersTest` (as iOS `HoldersTests`, and tmux's groups); UI `SessionsListTest` (`recentAndWorkspaces`, `holderTabs`, `noHoldersToHideWithOne`, `search`, `foldsAndInactive`, `unreadMark`, `limitsLine`, `renameAndClose`, `swipeActions`, `hostRow`, `emptyListAfterPairing` EN and RU), `DemoTest`
- Not yet: New session (Start agent, + and "New session here" call `onNewSession`, a no-op until its screen), the offline card with the sleeping cat, the relay trial banner

### Android: new session
New Session as on iOS: the computer (when there are several), Claude, Codex or Oh My Pi, a recent folder or any through the browser (Other…, a filter past 15 folders, Choose), the model (Default first, searchable past 12), the Herdr space (Automatic, New workspace, each space), a first message, and past conversations to continue. Folders, models, spaces and past conversations load side by side; the pages over the form don't stop them; Retry after a failed load brings back the folders and whatever else came back empty. The agent and each agent's model are remembered (`Prefs`). Started, the session shows in the list at once until the computer lists it. Route `Routes.newSession(folder, space, host, name)` (a group's "New session here" fills it in).
- Code: `android/app/src/main/java/com/relsett/mau/` (`ui/NewSessionScreen.kt`, `AppModel.kt` new session block, `Prefs.kt`, `ErrorWords.kt`, `ui/Root.kt` `moreRoutes`, `Demo.kt`)
- Flag: `MAU_DEMO_SLOW_RECENT=1`, `MAU_OPEN_ROUTE=<route>` (debug: a screen over the sessions at launch)
- Tests: unit `GuideTest.newSessionRemembersEachAgentsModel`; UI `NewSessionTest` (as `testNewSessionSpace`, `testNewSessionLoadsAtOnce`, `testNewSessionModel`, `test36_chooseOtherFolder`, `test30_resume`); live `LiveTest.startASessionAndOpenItsFile` (a test host, `-e ticket -e folder -e file`)

### Android: files the agents made
A file an agent wrote or named opens on the phone: Markdown as the chat shows it (web and mail links ask first), text and code as text, selectable, pictures to pinch, PDF pages (PdfRenderer), a web page in a WebView that loads nothing from the network and runs no scripts (WebRTC needs no load) until "Load from the web", and goes nowhere by itself (a tapped link asks first); anything else opens in another app through the FileProvider (`res/xml/file_paths.xml`: only the agents' files and the log), and Share sends it on. Fetched into `cacheDir/agent-files` with its progress, fetched again only when the computer's copy changed; offline, the copy from before, said so. A session's files (`Routes.files`), latest first; `FileCards` for the chat's messages (`Routes.file(path, session)`); `AppModel.chatOf` gives a session's chat (the demo's seeds until the session screen fills it in).
- Code: `android/app/src/main/java/com/relsett/mau/` (`AgentFiles.kt`: `AgentFiles`, `SessionFiles`, `FileCache`; `ui/FileScreen.kt`, `ui/SessionFilesScreen.kt`, `ui/Outside.kt`), `AndroidManifest.xml` (provider)
- Tests: unit `AgentFilesTest`; UI `FilesTest` (as `testAgentFiles`; the Markdown without its marks); live `LiveTest.startASessionAndOpenItsFile`

### Android: relays, settings, guide
Settings as on iOS but for statistics and the relay's purchase, each row with its icon (Material icons drawn as iOS's symbols, `res/drawable/ic_setting_*`): Leave the demo, Connection (Computers, also in a demo launched as such; Relays), Privacy (the policy), Help (How it works, Send log, Verbose log), About (Licenses, version). Relays: the list (ours and your own) sealed in the `SecretStore` (`relays`), add one checked from the phone (`checkRelay`), remove one, ours too, and put it back; each computer's relay, picked to move it there (`moveHost`, the phone checks it gets in first). Every link is made with the list (`setRelays` on a change), never with an address to bind to behind a VPN (Android sends every socket of the app into the VPN whatever it is bound to); `setNetwork` on a change of the default network or, behind a VPN, of the network under it (`DefaultNetwork`). At start the core gets the app's context (`CoreContext`), so DNS asks the network's resolvers; a code naming a listed relay without its token takes the list's. Codes are kept whole in the sealed hosts file (no `TicketTokens`). Licenses: `assets/ANDROID_NOTICES` (AndroidX, Kotlin, coroutines, CameraX, the Material icons, ZXing, JNA) and the repository's THIRD_PARTY_NOTICES copied in at build, their wrapped paragraphs run on to the phone's width (`Notices.reflow`; lists, links, copyright lines and rules keep their lines). The guide on the first launch (three pages: the cat, the install command to copy or send, Scan QR to the scanner; Skip, Try the demo), once (`guideSeen`), never over a computer paired before; again from How it works. MAU_TRACE=1 writes timed events and stalls to files/trace.txt.
- Code: `android/app/src/main/java/com/relsett/mau/` (`Relays.kt`: `RelayList`, `RelayCore`, `HostRef`; `DefaultNetwork.kt`, `CoreContext.kt`, `Connection.kt` (`LinkSetup`), `AppModel.kt` relay, guide and log blocks, `Trace.kt`, `Prefs.kt`, `ui/SettingsScreen.kt`, `ui/RelaysScreen.kt`, `ui/LicensesScreen.kt`, `ui/GuideScreen.kt`), `app/build.gradle.kts` (`copyNotices`), `assets/ANDROID_NOTICES`
- Flag: `MAU_SHOW_GUIDE=1|0`, `MAU_TRACE=1`
- Tests: unit `RelaysTest` (the list, its sealed file, codes with relays), `DefaultNetworkTest`, `GuideTest`; UI `SettingsTest` (as `testGuideOnFirstLaunch`, `testGuideFromTheMenu`, `testTryTheDemoFromPairing`, relays, licenses), `DemoTest.settingsOfTheDemo`; live `LiveTest.moveTheHostToAnotherRelayAndBack` (`-e relay http://<Mac>:<port>`, a local `iroh-relay`)

### Android: dictation
As on iOS, with two engines: on the computer (the default) or OpenRouter with your key (kept sealed in `SecretStore`; the rest in `Prefs`). On the computer the take goes to the computer of the session it is for (`Backend.transcribe`, routed by `HostID`), which reads it with its own Whisper ("Dictation on the computer") and answers with the text; the row says "Transcribing…", or "Getting the speech model ready on your computer… 42%" while that computer downloads its model the first time; Cancel stops it there too. An older host is "Update Mau on your computer: run the install command again." (`MauException.Outdated`); its other errors come through `sayFor`. Takes go side by side (a computer reads its own in turn). Whisper on the phone (whisper.cpp) is gone: too slow even on a flagship; a phone that had chosen it ("local") is on the computer now, and the 874 MB model it kept is deleted at start. Takes are 16 kHz mono WAV from AudioRecord (the speech-recognition source), with the microphone asked for at the first tap ("Allow the microphone in Settings." when refused); the phone's languages go as BCP 47 tags (the core turns them into Whisper's). Jobs, leftover takes, Keep recordings and the cloud question work as on iOS. Settings → Voice: On computer | OpenRouter (its key and model), Send right away, Keep recordings. The demo's computer "reads" every take as one request. The mic and its row (`MicButton`, `DictationRow`, `LeftoverTake`, `ListenForDictation`) are the composer's: `DictationViews.kt` says how it uses them; text for a session whose composer is closed goes to `Dictation.elsewhere` → `AppModel.dictated` (its draft, or sent through the outbox). No telemetry and no watch on Android.
- Code: `android/app/src/main/java/com/relsett/mau/` (`Voice.kt`: `Voice`, `VoiceSettings`, `VoiceEngine`, `Dictation` with `Take`, `KeptDictations`, `OpenRouter`, `Speech`, `Words`; `Wav.kt`; `Recorder.kt`; `Demo.kt` (`transcribe`); `ui/VoiceSettingsScreen.kt`; `ui/DictationViews.kt`), `Backend.kt` (`transcribe`, `keepDictation`), `Prefs.kt` (the voice block), `AndroidManifest.xml` (`RECORD_AUDIO`), `res/values*/strings_voice.xml`
- Flag: `MAU_FAKE_DICTATION="<text>|<seconds>[|<ready>]"` (no microphone; the computer first "gets its model ready" for `ready` seconds), `MAU_TRANSCRIBE_FILE=<wav>` (debug: the primary computer transcribes it into `transcribe.txt` in the app's external files: language, time, text); a test's launch keeps its voice settings, key and files apart from the owner's
- Tests: unit `SpeechTest`, `WavTest`, `DictationTest` (`theComputerGettingReadyIsShown`, `anOldComputerIsToldToUpdate`, `whisperOnThePhoneBecomesTheComputer`), `OpenRouterTest` (a server of our own); UI `VoiceSettingsTest`, `DictationViewsTest` (`theComputerGetsReadyFirst`); a real take on the emulator against a host of one's own (`MAU_TRANSCRIBE_FILE`)

### Android: session screen & chat
The list opens a session (`session/{id}`, read while open through `SeenWhileOpen`; a subagent's is `<id>#<agent>`) and the chat comes as on the iPhone: streamed from the computer while the screen is on the back stack (`AppModel.showing`), cached on disk per computer (`MacStorage` chats, pruned with what you have read a minute after the session ends), resumed where it was, the newest 600 items in memory with "Earlier" for more. Markdown (headings, lists, code, tables of up to three columns or cards), links that ask first (web and mail; other schemes only copy; a file path opens the file, `FileScreen`), the files a message names as cards under it (`FileCards`), ▶ for the commands Claude asks you to run (sent once, again only after asking), a long press to copy a message or select a part, steps folded into cards, subagents, recaps, pictures the agent names (`RemoteImages`, the first 8 by themselves), days and times. It opens at the end, follows news at the end and counts it while you read up ("N new", the jump button). The header shows the model, Claude's mode and the context, or how the link stands; its menu has Show files (`SessionFilesScreen`, fed the live chat through `chatOf`) and Session settings (rename, context and Compact, Claude's mode, model and effort; Codex's and Oh My Pi's model list and effort, between turns). Above the composer: the files changed this turn with their diffs (a sheet with Done on the right, as iOS's sheets have it; also Select text's and a task's output), the plan (in the working line while the agent works), "Working…" with Stop, background tasks and their live output. The demo plays its chats (`DemoBackend.watch`).
- Code: `android/app/src/main/java/com/relsett/mau/` (`SessionStore.kt` with `Block`, `TurnChanges`, `SessionBridge`, `SessionStores`; `ChatMarkdown.kt`, `ChatScroll.kt`, `SafeLinks.kt`, `RemoteImages.kt`, `SessionModels.kt`, `AppModel.kt` "The session screens", `MacStorage.kt` chats, `Demo.kt` played chats, `ui/SessionScreen.kt`, `ui/ChatView.kt`, `ui/ChatRows.kt`, `ui/ChatMarkdown.kt`, `ui/StatusCard.kt`, `ui/PlanCard.kt`, `ui/ChangesView.kt`, `ui/SessionSettings.kt`, `ui/Root.kt` routes)
- Flag: `MAU_DEMO_OPEN=<id>[/<id>]`, `MAU_DEMO_LONG`, `MAU_DEMO_LATER`, `MAU_DEMO_PICTURE`, `MAU_DEMO_RECAP`, `MAU_DEMO_FORM` (intent extras, debug builds)
- Tests: unit `SessionStoreTest`, `ChatMarkdownTest`, `ChatFollowTest`, `SessionModelsTest`, `ChatCacheTest`; UI `SessionTest` (`listOpensSessionInChat`, `runCommandAndCopy`, `opensAtBottomAndJumps`, `newsWhileReadingIsCounted`, `planAndMeta`, `workingSaysItsOwnWords`, `stopInterrupts`, `background`, `subagent`, `recap`, `remoteImage`, `mode`, `changes`)

### Android: composer, outbox & answering
The composer under the chat as on the iPhone: one field (its draft kept per session) and Send; "/" lists the agent's commands and "@" the project's files (`Backend.complete`, the agent's usual commands offline); + attaches photos (the system photo picker, a JPEG of at most 2048 px) and files (the documents picker; refused before copying over `max_upload_bytes`), kept in `noBackupFilesDir/uploads` until the computer has them. Every message goes through the outbox (`Outgoing`, kept per session in `MacStorage`, the time you pressed Send as `sent_ms`): it shows at once, faded until the computer confirms, then "Sent" or "Queued" (with Send now for Claude) until the transcript's copy takes its place (one the chat passes by, or never shows within 15 minutes, says "It didn't reach the chat.", as on iOS); one that fails says why with Retry (stamped anew), and a long press offers Copy, Select text, Edit and Delete; unconfirmed ones come back failed after a restart, and an earlier session's messages and draft under a reused id go (`belongs`, `startedAnew`, also when New Session starts one; its first message shows at once). Photos the transcript names show in your bubble. When the agent asks: the question with the change it is about (a line to a line, red and green), its choices ("No…" in red; "No, and tell…" focuses the field), or its question form one question at a time (single and multiple picks, your own words, Answer). The mic ("Android: dictation") stands in Send's place while there is nothing to send; a take that ends after its screen closed goes to its own session's draft, or through the outbox when dictations go at once (`Dictation.elsewhere` → `AppModel.dictated`).
- Code: `android/app/src/main/java/com/relsett/mau/` (`Outbox.kt`, `Uploads.kt`, `Composer.kt` `Composing`, `SessionStore.kt` outbox, `MacStorage.kt` drafts, outbox, uploads, `AppModel.kt` `send`, `retry`, `answer`, `answerForm`, `sendNow`, `complete`, `ui/Composer.kt`, `ui/Outbox.kt`, `ui/QuestionCard.kt` with `FormCard`)
- Flag: `MAU_TEST_PHOTO=1` (a picture attached), `MAU_DEMO_FORM=1`
- Tests: unit `OutboxTest` (after `OutboxTests`), `SentMessagesTest` (`aMessageJoinedToAnotherIsTakenByThatCopy`, `aMessagePassedByALaterOneSaysSo`, `aMessageNeverSeenForAQuarterOfAnHourSaysSo`), `ComposingTest`; UI `ComposerTest` (`sendEchoes`, `choicesAnswer`, `queuedWhileWorkingAndSendNow`, `questionForm`, `suggestions`, `attachMenu`, `photo`, `refusalAsksForWords`, `dictationReachesTheSession`, `dictationGoesOnAfterTheScreenCloses`)

### Android: phone tour
The Android app's tour on the real phone against its own Mac, as `MauPhoneTour` on the iPhone for what Android has: the list, New session looked at and cancelled, the Mac's sessions only read, and a Claude session in `~/mau-sandbox/<run>` that is sent to, queued behind, asked through a form, made to write a file, dictated to, stopped, renamed and closed; leftovers closed by `testZ_cleanup` and the script. It pairs under the test identity (`MAU_TICKET`), so the owner's pairing, drafts and list stay as they were; a test's launch keeps the list's tab and folds to itself (`AppModel.isTest`, `ListPrefs`). `scripts/phone-test-android pair` puts a fresh code on the phone's clipboard for Paste code.
- Code: `scripts/phone-test-android`, `android/app/src/androidTest/java/com/relsett/mau/PhoneTour.kt`, `PhoneClip.kt`, `Ui.kt` (`model`, `settle`), `MauApplication.kt` (`current`), `ui/SessionsScreen.kt` (test prefs), `.claude/skills/phone-test/SKILL.md` (Android)
- Tests: `PhoneTour` (`testA_list`, `testB_newSessionSheet`, `testC_readSessions`, `testD_sandboxClaude`, `testZ_cleanup`; skipped without `-e ticket`)

### iOS build, website & assets
Rust core xcframework + Swift bindings, XcodeGen project; landing page and privacy policy (GitHub Pages); license, CLA, SECURITY.md, notices; icon candidates from OpenRouter.
- Code: `scripts/build-ios-core`, `ios/project.yml`, `core/uniffi-bindgen.rs`, `docs/`, `ios/AppStore/listing.md` (store texts EN/RU, privacy answers, review notes), `ios/App/PrivacyInfo.xcprivacy`, `LICENSE`, `CLA.md`, `SECURITY.md`, `THIRD_PARTY_NOTICES`, `scripts/icon-gen`
- Tests: none
