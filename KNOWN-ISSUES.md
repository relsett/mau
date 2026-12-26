# Known issues

Bugs and test failures we have seen and not fixed yet. Add one when you find it, remove it in
the PR that fixes it. Say where it was seen and what is known about the cause.

## App and host

### Behind a VPN the phone drops a relay link once to look for a direct path
About 36 s after connecting (`RELAY_ONLY_SWITCH` and the next ping), a link that goes through
the relay with a VPN up is closed and dialed again on the physical interface, once per network.
The host is out of reach for 4 to 5 s, also with a chat open, and often no direct path is found.
Doing it only while no chat is open and nothing is being sent would hide it; put off for now.
- Seen: iPhone on LTE, 2026-12-26, twice out of two (from the trace's times and the code).
- Code: `core/src/client.rs` (`Ways::move_for_direct`, `run`).

### Our relay's datacenter is out of reach from some networks at times
From the owner's home ISP (MGTS, Moscow) relay.driftstatic.com (Yandex Cloud KZ) stops answering
for minutes now and then, while the server itself is fine and other networks reach it. Our second
relay (relay-ru.driftstatic.com, Yandex Cloud RU) is for that: a host that cannot reach the first
for 30 s moves there, and new apps look for it there. What is left:
- A phone that cannot reach the first itself spends its two tries there (up to about 35 s) before
  it looks on the second, on each launch: where it last found the host is kept only while the app
  runs (`Inner::relays`), not across launches.
- Apps from before look only on the first: while the host is on the second they cannot reach it
  (they could not while the first was out of reach anyway, unless only the host was cut off).
- Notifications go through the push server on the first relay's server (`PUSH_URL`): while the
  host cannot reach it, alerts are lost (no retry or queue).
- Seen: the owner's Android phone, 2026-12-01.
- Code: `core/src/client.rs` (`run`, `candidates`), `host/src/main.rs` (`keep_on_ours`),
  `host/src/relay.rs` (`Fallback`).

### A VPN with a kill switch started after the host cuts it off
The host binds UDP to the physical interface's address so a TUN VPN (Clash) does not carry it.
When a full-tunnel VPN puts its default route on `utun`, the host keeps that address while the
Mac has it (`to_bind`): binding all interfaces would put it in the tunnel. A VPN that also drops
everything outside the tunnel (a pf kill switch: Mullvad, ProtonVPN, corporate lockdown) then
leaves the endpoint without its relay, and `keep_on_ours` does not help: its fresh look at the
first relay binds all interfaces, goes through the tunnel and gets in. Phones cannot reach the
Mac until the VPN goes off or the host restarts. Not seen; found in review of the rebind (PR #42),
and the host behaved the same before it. A fix: with the address kept for want of a physical
default route, an endpoint silent for `down_for` while a fresh look gets in rebinds to all
interfaces.
- Code: `host/src/main.rs` (`to_bind`, `watch_address`, `keep_on_ours`).

### Caddy's logs on our second relay's server are kept as that server keeps them
On the first relay's server Caddy logs into the "mau" journal namespace, kept 14 days as the
privacy policy says (`relay/caddy-logs.conf`). On the second its Caddy is not ours to restart, so
its error lines for the relay's site (a client's address when the relay behind it does not answer,
seen while it started) go to the system journal, kept by size, not by days. The relay's own logs
are in the "mau" namespace on both.
- Code: `relay/deploy` (`MAU_RELAY_ONLY`).

### Our second relay has no per-address connection limit
On the first relay's server nftables lets one address hold at most 64 connections to 443
(`relay/mau-relay.nft`). The second shares 443 with other sites, whose clients would count
too, so it has only Caddy's cap of 4096 relay clients: one address can take them all.
- Code: `relay/deploy` (`MAU_RELAY_ONLY`), `relay/mau-relay-only.caddy`.

### Behind a VPN on Android, one Wi-Fi for another is not heard at once
The app hears of a network change behind a VPN only from the transports of the VPN's network
(`DefaultNetwork`): Wi-Fi gone or back, cellular instead. Moving from one Wi-Fi to another
keeps them the same, so the core finds the old path dead by its ping (up to about 23 s).
- Code: `android/app/src/main/java/com/relsett/mau/DefaultNetwork.kt`, `AppModel.watchNetwork`.

### Android notifications can come late on Xiaomi (HyperOS, MIUI) and other phones that save battery hard
FCM sends Mau's pushes as high-priority data messages, which Android delivers at once even in
Doze; but HyperOS's battery saver, with the app left on its default ("Battery saver" not set to
"No restrictions", Autostart off), can hold them until the phone wakes or the app is opened,
and after a swipe from the recents it may drop them. Other makers' savers (Samsung's sleeping
apps, Huawei, OnePlus) do the same. The app says nothing about it; for now the fix is by hand:
Settings → Apps → Mau → Battery saver → No restrictions, and Autostart on.
- Code: `android/app/src/main/java/com/relsett/mau/MauMessagingService.kt`, `push/fcm.go` (`"priority": "high"`).

### On iOS behind a VPN, a relay-only link still leaves for the physical network once
A connection that stays on the relay for 30 s behind a VPN moves to the physical interface once
per network for a direct path. Where that network cannot reach the relay, the link is down for
up to `MOVE_TIMEOUT` (8 s) before it goes back. Trying the move beside the live connection,
switching only when it connects, would avoid that.
- Code: `core/src/client.rs` (`Ways::move_for_direct`).

### The host keeps a push token Apple says belongs to another app
The push server answers `400 DeviceTokenNotForTopic` for a token from an app with another
bundle ID (here most likely an install from before the rename to `com.relsett.mau`). The host
drops a token only on 410, so it keeps sending to this one on every event: 13,109 failures in
this Mac's `~/Library/Logs/mau-host.log` by 2026-12-01. Notifications still reach the phone
through its good token. New installs have no such token; a fix is to forget a token on
`DeviceTokenNotForTopic` (and on `BadDeviceToken` in both environments), in a host release.
- Code: `host/src/push.rs` (`post`, `Sent::Gone`).

### A watch reply the phone gives up on is still read by the computer
With dictation on the computer, a reply from the watch that the watch drops (its Cancel) or
that the phone stops waiting for (its background time ran out) is only marked `cancelled` on
the phone: its Task goes on, so the core's `CancelToken` is never cancelled, the computer reads
the whole take and its next take waits behind it. The text is thrown away. A fix is to keep each
reply's Task by id and cancel it on `.cancel` and in `expired`, without telling the watch of
a failure twice and without reporting the cancel as `dictation_failed`.
- Seen: review of PR #28 (2026-12-01); from before it.
- Code: `ios/App/WatchLink.swift` (`case .cancel`, `expired`, `reply`).

### The phone tour's tap on Save in the Rename alert doesn't land
In the phone tour (`tidy` in testD and testE) the list's Rename alert still showed the new
name after the test tapped Save, and the test had to cancel it. Renaming by hand on the same
phone works (checked 2026-12-01), and the simulator's `test12_renameAndClose` passes, so it is
the synthetic tap (iOS 26 glass has eaten them before), not the app.
- Seen: phone tour 2026-12-01 (run41), screenshot `rename` then `renamed` with the alert up.
- Code: `ios/UITests/MauPhoneTour.swift` (`tidy`).

### On Android a dictation that comes out empty goes without a word
The take is deleted and the composer is back as it was. The iPhone keeps it with "Nothing
heard." and Retry; Android should do the same.
- Code: `android/app/src/main/java/com/relsett/mau/Voice.kt` (`transcribe`).

### After /new in a Codex pane on Codex's shared server, the old chat shows until the first message
A `codex` working through Codex's shared server cannot say which thread it shows; the host matches
panes to the server's threads by command line, name, first message and the time its `codex`
started (`codex_daemon::link`). After `/new` the new thread has none of these until its first
message, while the old one still counts as made when the pane started, so until then the pane
keeps its previous chat; the first message (on its screen) moves it. Two `codex` started in one
folder that both waited at its trust question have no chat until each shows its first message.
- Seen: Codex 0.174 with the daemon, 2026-12-07.
- Code: `host/src/codex_daemon.rs` (`link`).

### Codex Desktop's app-server listens without a token
The server Mau starts for Codex Desktop is a WebSocket on 127.0.0.1 without authentication, so another local process (another account on the Mac too) can connect and run Codex as this user. The server supports `--ws-auth capability-token`, but Codex Desktop sends no token on its local connection, and it cannot use a Unix socket: it connects through its own SOCKS proxy, which fails on `ws+unix://` ("Received invalid Socks5 initial handshake"). Tried against Codex Desktop 158.0.8127.89 on 2026-12-02.
- Code: `host/src/codex_app/proc.rs` (`server_args`).

### Codex Desktop's own MCP tools reject Mau's app-server
Codex Desktop authorizes its `codex_app` tools pipe by process ancestry as well as signature. The server supervised by Mau descends from `mau-host`, not ChatGPT.app, so its MCP children are rejected and tools such as `create_thread`, `send_message_to_thread` and `automation_update` are unavailable. Ordinary Mau chat, messages, approvals and Stop do not depend on those tools. Secret `requestUserInput` questions are rejected as unsupported rather than shown in Mau's ordinary text field. `AnswerForm` has no request identity, so a very late answer to an identical replacement form cannot be distinguished from an answer to the current one. Reproduced against Codex Desktop 26.1120.50957 / CLI 0.171.0-alpha.13.2 on 2026-12-01.
- Code: `host/src/codex_app/`, `ios/App/FormCard.swift`.

### A Herdr tab named "7", "Shell" or "New thread" shows the agent's title
Herdr labels a tab itself with its number, "Shell" or "New thread" until the agent names it,
and its API does not say whether a label is its own or yours. So the host takes those labels
for Herdr's and shows the agent's title (or the folder), even when you chose that name, at
the desk or on the phone. Keeping such names on the host would hide a later desk rename.
- Seen: by design since the fix for Herdr 0.9 tabs reading "1" on the phone.
- Code: `host/src/sessions.rs` (`herdr_default_label`).

### A Herdr GUI session renamed on the phone keeps its tab's name in the app
The core has no tab names (they are the app's), so the name stays in Mau; the app's own
`tab.rename` works only through its window's socket.
- Seen: by design in the first Herdr GUI support, 2026-12-14.
- Code: `host/src/server.rs` (`rename`).

## Server

### A host the phone left keeps its place on the relay license
A phone key thrown away (Forget, another Mac, a host forgotten) releases its own place
(`"release": true`), but the hosts the phone named stay under the license: a host still running
is seen by the relay all the time, so it never goes a month unseen (`slotIdle`) and keeps its
place. A person switching among many Macs within a license could fill its 20 places with hosts.
Releasing hosts too would need care: another phone on the same license may still use the host.
- Seen: review of the identity fixes (PR #12), 2026-11-29.
- Code: `push/license.go` (`handleLicense`), `push/state.go` (`release`, `bind`, `freeSlotLocked`).

### A refund is seen only when a phone sends it
The push server ends a refunded relay license only when some phone sends the revoked
transaction (StoreKit hands it to the app after the refund). It does not take App Store Server
Notifications V2, so a refunded purchase whose phone never asks again keeps its license.
- Code: `push/license.go` (`handleLicense`), `push/state.go` (`revoke`).

### A flood of new relay devices keeps real new ones out
The push server notes at most 20 new relay devices a minute (`newEndpointsMinute`) and
refuses the ones it cannot note (enforced only), so that made-up keys cannot ride free. While
someone floods the relay with made-up keys at that rate, real new devices compete with them for
those 20 places and may not get in while the flood lasts; devices it already knows are not
affected. The relay's access check carries only the device's key, not its address, so the
server cannot tell them apart there. A phone's license request does carry an address: it notes
the phone and the hosts it names on a budget per address (`notedPerAddressHour`), so they get in
once the app has asked; a new host whose phone has not named it yet waits. Someone with many
addresses can spend those budgets too and fill the store with devices in their trial.
- Code: `push/license.go` (`access`, `handleLicense`), `push/state.go` (`admit`, `note`, `roomLocked`).

### Many addresses can still fill the relay
Each IPv4 address and each IPv6 /64 may hold at most 64 connections to 443
(`relay/mau-relay.nft`), so taking all 4096 of the relay's places (`relay/mau-relay.caddy`)
takes 64 addresses; an IPv6 /48, which anyone can rent, has 65,536 /64s. Past 65,535 addresses
or /64s holding a connection, new ones are not counted at all (the nftables sets are full). Many
real users behind one carrier-grade NAT could also reach 64 together (a reset for the 65th).
- Code: `relay/mau-relay.nft`, `relay/deploy` (step 5), `relay/mau-relay.caddy`.

### The install line fails while the repository is private
The host is downloaded from this repository's GitHub releases, which GitHub serves without
signing in only for a public repository: until it is made public, the install line (and the
old address, which redirects there) answers 404, and `UPLOAD=1 scripts/release-host` ends
saying the latest release cannot be downloaded. Release only after the repository is public.
- Code: `scripts/install.sh` (`REPO`, `TAG`), `scripts/release-host`, `relay/mau-relay.caddy` (`@dl`).

## Tests and tooling

### The Android tour after `scripts/test-android`: "The computer forgot this phone"
Every test launch on Android (`MAU_UNPAIRED`, `MAU_TICKET`) keeps its key under the same test
identity (`phone-key.test`). `ComputersTest` forgets a computer at its end, and `forget()` wipes
that identity, so the tour's kept code (`~/.config/mau/android-tour-ticket`, already used) no
longer belongs to the key the tour pairs with: the list says "The computer forgot this phone",
the host log says `refused: not paired`, and the tour passes with "the Mac did not answer"
notes in every step. Run the tour after the UI suite with `FRESH=1`; then it passes clean.
- Seen: release regression 2026-12-01 (`run=rel2`; `FRESH=1 … run=rel3` passed, no notes).
- Code: `android/app/src/main/java/com/relsett/mau/AppModel.kt` (`forget`, `"phone-key.test"`),
  `Connection.kt` (`forgetIdentity`), `ComputersTest.kt`, `scripts/phone-test-android`.

### Four watch UI tests fail on main and develop
`scripts/test-watch`: testB_phoneAwaySaysSoAfterTwoMisses (no "not reachable" in 20 s),
testC_noMacSaysHowToPair (no "Pair iPhone"), testD_aLostMacSaysHowOldTheListIs (the line reads
"Can't reach the computer., Updated 10 min ago", the test wants "No connection to the Mac") and
testE_aChatStillLoadingShowsASpinner (no `chat-loading`). A, F and G pass. The tests look older
than the watch's words now; nothing under `ios/Watch` differs between main and develop.
- Seen: watch simulator 2026-12-02 (develop 61b1130 and main 198f3da, the same four).
- Code: `ios/WatchUITests/MauWatchUITests.swift`, `ios/Watch/`.

### `test99_forgetTheMacRevokesThePhone` fails with `SECOND=1`
With a second computer paired (`SECOND=1 scripts/test-ios`, needed for test39 and test40),
forgetting the first leaves the list of the second, not the pairing screen the test waits for:
"no pairing screen after Forget". Without `SECOND=1` it passes. Fails the same way on main.
- Seen: simulator 2026-12-01 (develop 61b1130 and main 198f3da).
- Code: `ios/UITests/MauUITests.swift` (`test99_forgetTheMacRevokesThePhone`).

### Android `PairingTest.aComputerThatDoesNotAnswer` sometimes never pairs on the emulator
The test copies a code (`Ui.copy`), then taps Paste code. Android 13+ shows its clipboard
preview in the bottom left right after a copy, and on a 1080-wide screen its buttons lie over
Paste code: when the tap comes while the preview is up, the preview takes it and the scanner
stays (screenshot at the failure: the scanner under the preview). Seen on the API 36
emulator (emulator-5560) with `android-list`'s build, from 1 in 6 runs to 3 in 4; main's build
passed 8 in a row the same hour, though neither the scanner nor pairing differ between them. `device_config` cannot turn the preview off
there. A fix is to wait for the preview to go, or paste without the system clipboard.
- Code: `android/app/src/androidTest/java/com/relsett/mau/PairingTest.kt`, `Ui.kt` (`copy`).

### Android UI tests: polling the screen can lose a change the app makes meanwhile
On the Xiaomi 17 Pro Max (HyperOS 3), `ComposerTest.questionForm` failed about 1 run in 2: after
Answer, the demo cleared the form and set the session working on the main thread, the store
held `form=null, status=WORKING`, yet the screen never recomposed (the semantics tree still had
the form and no working line; advancing the test clock, `sendApplyNotifications` and 3 s more
changed nothing; writing `status` again brought it up to date at once). By hand, the same steps
never failed (6 of 6), and with the test waiting on the model alone (`Ui.settle`, the main thread
only) and then checking the screen, it passed 20 of 20 and 16 of 16. So the test's own polling of
the tree from the instrumentation thread, at the moment the app writes, loses that write's
invalidation (a Compose test-harness race, not seen in the app). `questionForm` now settles on
the model first; another test that waits on the screen for a change the demo makes in the
background can still hit it: wait with `Ui.settle` first.
The same phone's tour saw the list's search field stay empty after `performTextReplacement`,
`performTextInput` and even `input text` while the live list kept changing (by hand it takes text
every time), so `PhoneTour.tidy` finds its row by the card naming the run's folder instead.
- Seen: phone e6c3e55c, 2026-12-01 (compose ui-test 1.8.3).
- Code: `android/app/src/androidTest/java/com/relsett/mau/Ui.kt` (`settle`), `ComposerTest.kt` (`questionForm`), `PhoneTour.kt` (`tidy`).

### The tour leaves sandbox sessions open in Herdr
`tidy()` does not find the sandbox row in the list ("sandbox row not in the list") and
`testZ_cleanup` passes anyway: one full tour left 12 panes under `~/mau-sandbox/run11`.
Until fixed, after a tour run `herdr pane list` and `herdr pane close` every pane whose
`cwd` is under `~/mau-sandbox` (only those).
- Seen: phone tour 2026-11-24 and 2026-11-25 (`testP_agentFiles`, `testR_runCommand`).
- Code: `ios/UITests/MauPhoneTour.swift` (`tidy`, `find`, `testZ_cleanup`).

### `MauPhoneTour/testK_dozingCatInRecent`: "the sandbox card never showed finished in Recent"
The step starts a Claude session in the sandbox, sends "sleep 20, then reply", goes back to
Recent and waits 2 minutes for the card to say Finished. The reply comes (the chat shows "cat
done" a minute in), yet the card the host sends still says Working when the step gives up,
while other cards in the same list turn Finished. Herdr itself says `done` about 20 s after the
turn (`herdr agent get`), and a fresh scan (`mau-host list`) says Idle, also when the box is
emptied with Ctrl+U first as the host does; so it is in what the running host keeps for a
session the phone has just had open. Main's app fails the same against the same host.
- Seen: phone tour 2026-12-01 and 02 (run60, run61 with develop's app; run64 with main's app),
  host develop 61b1130.
- Code: `host/src/sessions.rs` (`scan_herdr`, `herdr_session`, `add_transcripts`).

### Tour steps that pass with notes
- `testN1_photo`: "no picture attached": needs a Debug build with `MAU_TEST_PHOTO=1`
  (`CONFIG=Debug scripts/phone-test …`).
- `testN3_continue`: "the continued session shows none of its earlier messages": it takes the
  newest past conversation in any sandbox run's folder (run18's "Sea report" on 2026-11-30),
  not necessarily one with the messages it looks for (tea or coffee, a colour, a picture).
- `testO_answerForm`: "no omp-ask session": it needs a session already waiting on a form
  (`FORM_SESSION`, `~/mau-sandbox/omp-ask` by default).
- `testN8_dictateOnComputer` fails, not just notes, in the whole tour's Release build: the phone's
  voice saying the message (`FakeSpeech`) is Debug only, so the take is the room and Whisper
  makes up a phrase ("the computer's text did not reach Claude"). It passes with
  `CONFIG=Debug scripts/phone-test -b MauPhoneTour/testN8_dictateOnComputer,MauPhoneTour/testZ_cleanup`
  (2026-12-02, run65).

### `scripts/test-ios` stops after 15 minutes
The watchdog waits 900 s for the summary line, then kills xcodebuild. The whole UI suite
(40 tests) takes longer, so the run stops partway with no summary line (after `test31` on
2026-11-25). Run the rest with `ONLY="-only-testing:MauUITests/MauUITests/<test> …"`.
- Code: `scripts/test-ios` (`seq 900`).

### `scripts/test-ios` stops after the first test bundle or class
The watchdog stops xcodebuild at the first "Test Suite '…tests' passed|failed" line. With
several `-only-testing` entries in `ONLY` (unit and UI tests together, or two UI tests), that
line can come after the first part, and the rest never runs ("Executed 0 tests"). Run one
`ONLY=` entry at a time.
- Seen: simulator 2026-11-29 (`MauTests` with `MauUITests/...`).
- Code: `scripts/test-ios` (the `grep -q "Test Suite '.*tests'"` loop).

### `test9_noTimeUnderEachMessage` fails
It asserts there is no time under a message, but every message has its time since the chat
began showing it. The test is stale: change it to what the chat shows now, or remove it.
- Seen: simulator 2026-11-25.
- Code: `ios/UITests/MauUITests.swift`.

### `test13_photo` can fail with "Failed to terminate com.relsett.mau"
The simulator did not let the app go between launches; the test passed when run again alone.
- Seen: simulator 2026-11-25.

### `MauPhoneTour/testZ_cleanup`: "the rename dialog stayed"
Seen once on the phone (2026-11-30, run32) after `testR_runCommand` and `testN5_askedWhileAway`: the
Rename alert did not close after Save, and the step left the run's Claude and Codex panes open in
Herdr. Close them by hand (`herdr pane list`, the panes under `~/mau-sandbox/<run>`). The same
step passed in the run before.

### `test12_renameAndClose` on the iOS 27 simulator, `test24_newsWhileDraggingWaits` under load
Listed in the `regression` skill: the first fails on old commits too, the second is flaky
when the Mac is busy (run it alone before calling it a failure).

### `test30_resume` failed once in the whole `MauUITests` run
"no past conversations": New session did not list "An old conversation" that `past` had just
written. Passed alone, after test28/test29/test3, and in another whole run of the same commit;
the cause is not found yet. Run it alone before calling it a failure.
- Seen: simulator, 2026-12-21 (branch test23-follow).
- Code: `ios/UITests/MauUITests.swift` (`test30_resume`), `ios/App/NewSessionView.swift` (`loadPast`, `prefix(15)`).

### `e2e_tmux_fake_agent` can time out on "new session ready"
Run with the other e2e tests (`cargo test -p mau-host e2e`), the session it starts once did not
show "FAKE READY" within 20 s; run again alone, it passed.
- Seen: Mac 2026-11-26.
- Code: `host/src/e2e.rs`.

### `test39_addHostByPaste` expects the first host to be called "Host"
`scripts/test-ios` passes the ticket `mau-host pair` prints, which now ends in `#<Mac's name>`;
`AppModel` takes that as the primary's name (`MacBook-Pro`), so the last assertion, a menu
entry labelled "Host", fails. The rest of the test (paste, connect, both hosts listed) passes.
- Seen: simulator 2026-11-26 (branch ios-harden, which does not touch this).
- Code: `ios/UITests/MauUITests.swift` (`test39_addHostByPaste`), `ios/App/AppModel.swift` (`primaryName`).

### `the_phone_answers_a_permission_prompt_through_its_waiting_hook` failed once in a full run
`cargo test --workspace` failed it once (`host/src/hooks.rs:681`); alone and in two more full
runs it passed. Likely timing under load.
- Seen: Mac 2026-12-01 (branch holder-tabs, which does not touch hooks).
- Code: `host/src/hooks.rs`.
