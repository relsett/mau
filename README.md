# Mau

Claude wants to `rm -rf migrations/`. You're in line for coffee. Tap **No**.

Mau puts the coding agents running on your computer on your iPhone, Apple Watch and Android
phone. Same agents, same terminal panes. Answer them from anywhere, and when you sit back down, they're
right where you left them.

Free and open source. **[Get it on the App Store](https://apps.apple.com/app/id6839684029)**, and for
Android **[in RuStore](https://www.rustore.ru/catalog/app/com.relsett.mau)** or as an [APK](https://github.com/relsett/mau/releases/latest/download/mau.apk).

<img src="docs/img/00-hero.jpg" width="100%" alt="Herdr on a computer and Mau on an iPhone showing the same three agent sessions">

## Set up in a minute

On a Mac or a Linux machine with Herdr or tmux, run:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh
```

Scan the QR code it prints with Mau, and your agents show up on the phone. No account, no SSH,
no VPN, no ports to open.

<img src="docs/img/01-zero-setup.jpg" width="100%" alt="Install the host, scan its QR code with Mau, and the agents appear on the phone">

## What you get

- **Questions turn into buttons.** "Allow this edit?" arrives as a card with Yes and No, and a
  plan arrives as a checklist you can approve.
- **You know when it's your turn.** A notification, a Live Activity on the lock screen, a tap
  on the wrist.
- **Talk back.** Dictate a reply. Whisper transcribes it on the iPhone, so your voice stays there.
- **Start work from the couch.** Launch a new agent in any Herdr workspace or folder, and find
  it running when you get to your desk.
- **One list** for Claude Code, Codex, Oh My Pi and Antigravity CLI.
- **Private.** End-to-end encrypted. Notifications are sealed on your computer, so our servers
  and Apple only ever carry ciphertext.

<img src="docs/img/03-keep-going-on-your-phone.jpg" width="100%" alt="Answering an agent's question from the phone">
<img src="docs/img/04-reply-by-voice.jpg" width="100%" alt="Dictating a reply, transcribed on the iPhone">
<img src="docs/img/05-start-from-the-phone.jpg" width="100%" alt="Starting a new agent in a Herdr workspace from the phone">

## Made for Herdr

Herdr keeps every agent in its own pane and knows which one needs you. Mau carries that picture
to your phone: the same workspaces, in the same order, with the same state. An agent never
leaves its pane, so nothing is lost on the way between your desk and your pocket.

Plain tmux works too: Mau finds agents in any pane and groups them by folder.

Codex Desktop works on the Mac as well. Mau starts its bundled app-server and relaunches the
app once; after that the same threads, messages and approvals stay in step on the desk and phone.

<img src="docs/img/02-vibe-code-in-herdr.jpg" width="100%" alt="Claude Code, Codex and Oh My Pi side by side in Herdr workspaces">
<img src="docs/img/06-back-at-the-laptop.jpg" width="100%" alt="Back in Herdr, the agent started from the phone is running in its workspace">

## What it costs

The app is free, every feature of it, notifications included. Mau connects your phone and
your computer through a relay. Ours is free for 14 days, then $9.99 once (1000 ₽ in RuStore), for up to
20 of your devices. A relay of your own is free forever: see [Your own relay](#your-own-relay). The code
is AGPL.

## How it works

```
 Apple Watch                  iPhone: Mau app                          Computer: mau-host
 ┌──────────┐  WatchConn-   ┌──────────────────┐                   ┌─────────────────────┐
 │ Mau      │◄────────────►│ SwiftUI app      │  iroh (QUIC),     │ watches Herdr and   │
 │ (watch)  │  ectivity     │ mau-core (Rust)  │◄═════════════════►│ tmux panes, agent   │
 └──────────┘               │ WhisperKit       │  end-to-end       │ transcripts, hooks; │
                            └────────▲─────────┘  encrypted        │ types into panes    │
                                     │                             └──┬───────────────┬──┘
                                     │      ┌──────────────────┐      │               │
                                     │      │ iroh relay       │◄ ─ ─ ┘ every link    │
                                     │      │ (relay/)         │  starts here         │
                                     │      └──────────────────┘                      │
                                     │                                                │ sealed
                                     │   APNs    ┌──────────────────┐                 │ alert
                                     └───────────│ push server      │◄────────────────┘
                                                 │ (push/)          │
                                                 └──────────────────┘
```

- **Pairing.** `mau pair` on the computer shows a QR code; the phone scans it once. The code
  carries a one-time secret, good for 3 minutes, and from then on the computer knows the phone
  by its key.
  `mau pair` waits and says which phone paired; `mau phones` lists them, `mau forget` drops one.
- **The link.** Phone and computer talk over [iroh](https://github.com/n0-computer/iroh):
  QUIC, encrypted end to end between the two devices' keys. Every connection starts through an
  iroh relay: the phone finds the computer there by its key, and Mau has no other way to find
  it, even on the same network. Once they are connected, iroh looks for a direct path (same
  network, or hole punching across networks) and moves the traffic there when it finds one;
  otherwise it stays on the relay, which forwards encrypted packets it cannot read.
  Ours is two relays in different datacenters, one to you: the computer listens on the first,
  and on the second while it cannot reach the first; the phone looks for it on both.
- **The computer.** `mau-host` finds the agents' panes in Herdr workspaces (and plain tmux),
  reads their transcripts and Claude Code hooks to know what each one is doing, and types what
  you send into the pane.
- **Notifications.** When an agent finishes or asks something, the computer seals the alert with a
  key only your phone holds (AES-256-GCM) and hands it to the push server, which passes it to
  Apple's push service (APNs), or for an Android phone to Firebase Cloud Messaging. The phone's
  notification extension (on Android, the app) opens it. The push server, Apple and Google see
  only ciphertext.
- **Dictation.** On the iPhone with Whisper (WhisperKit; the computer downloads the model
  from Hugging Face and copies it to the phone over the Mau link); on the computer, where the
  phone sends the recording over the Mau link and `mau-host` runs Whisper itself (whisper.cpp,
  Metal on an Apple-silicon Mac, the CPU on an Intel Mac and on Linux); or through OpenRouter with your own API key. For the
  computer's own Whisper the host downloads large-v3 turbo (one 874 MB file, pinned and checked
  against its SHA-256) at the first dictation into `~/Library/Application Support/Mau/Models`
  (Linux: `~/.local/share/mau/models`); it takes about 1 GB of memory while loaded and is let go
  after 10 minutes without dictation. On an Intel Mac and on Linux it needs AVX2 (x86_64) or
  ARMv8.2 with dot product (arm64).

| Directory | What |
|---|---|
| `ios/` | The iPhone app, its notification and Live Activity extensions, the watch app (SwiftUI) |
| `core/` | `mau-core`: the Rust protocol and iroh client, linked into the app through UniFFI |
| `host/` | `mau-host`: the companion on the computer (Rust) |
| `relay/` | Config and deploy script for the iroh relay |
| `push/` | `mau-push`: the push server for APNs and FCM (Go) and its deploy script |
| `vendor/` | Patched copies of `iroh` and `netdev` (see `MODIFIED.md` in each) |
| `scripts/` | Build, release, test and notice-generation scripts |
| `docs/` | The website (GitHub Pages): landing page, privacy policy, screenshots |

## Installing the host

The host runs on a Mac with macOS 11 or newer, Apple silicon or Intel, or a Linux machine,
x86_64 or arm64, with systemd (a server is fine, over ssh too), next to Herdr or tmux:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh
```

It installs `mau-host` in `~/.local/bin` (on the Mac signed and notarized, on Linux checked
against our signature with `ssh-keygen`), starts it at login
(launchd on the Mac, a systemd user unit on Linux, kept running after you log out), links
`mau`, and shows the pairing QR code. Scan the code with the app, or copy the line under it and
paste it. More computers are added in the app: Settings → Computers → Add computer, and
`mau-host pair` on that computer.

Mau finds the agents already running in Herdr or in any tmux pane, so nothing changes in how
you start them. Outside both, `mau claude`, `mau codex` or `mau agy` (Antigravity CLI)
starts a new tmux session named after the folder. Pass the agent's usual arguments. Inside
tmux or Herdr it just runs the agent.

`MAU_LANG=ru` before `sh` makes the host's notifications Russian. The host comes from this
repository's [releases](https://github.com/relsett/mau/releases); the same line updates it.

For the phone to open files the agents leave in Documents, Desktop or Downloads, give
`mau-host` Full Disk Access (System Settings → Privacy & Security → Full Disk Access, add
`~/.local/bin/mau-host` with +): macOS keeps a program launchd starts out of those folders,
and it never asks.

### Your own relay

Our relay is free for 14 days, then takes a one-time purchase; a relay of your own is free.
The app and the host use our relay unless you pick your own: any `iroh-relay` 1.x server with a
TLS certificate (it can get one itself through ACME), with or without an access token. In the
app, Settings → Relays → Add relay (the phone checks it gets in), then pick it for a computer under
Computers: the host checks it can reach it too, moves there and the phone follows. Or on the host:

```sh
mau relay                                   # which relay it listens on
mau relay set relay.example.com --token     # move there, asking for its token (the running host follows)
mau relay reset                             # back to ours
```

`--token -` reads the token from stdin and `MAU_RELAY_TOKEN_INPUT` passes it in the environment
(for scripts); `--token T` works too, but puts the token where `ps` shows it.

A host on its own relay puts it in its pairing code, so a phone that scans it finds the host
there. The phone uses that relay for that host only; add it under Relays to look for other hosts
there or move them to it. Another phone paired with the same host finds it on a new relay if that
relay is in its list;
otherwise it needs the new code. You can take our relay out of the list in the app. Notifications
still go through our push server, which sees only sealed alerts.

## Building from source

You need an Apple-silicon Mac with:

- Xcode 26 or later;
- Rust through [rustup](https://rustup.rs), with the iOS targets:
  `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`;
- [XcodeGen](https://github.com/yonaskolb/XcodeGen), tmux and CMake (the host builds whisper.cpp):
  `brew install xcodegen tmux cmake`;
- Go, only for the push server.

### The relay

Our relays let a device in during its free trial or under a license: they ask our push server
about each one (see the relay license in [FEATURES.md](FEATURES.md)). Until that is switched on
they take an access token instead, which is not in this repository: `core/build.rs` bakes it
into the official builds from `MAU_RELAY_TOKEN` or `~/.config/mau/relay-token`. A build without
it works the same, except that it cannot use our relay then: run a relay of your own (see below)
and pick it on the host with `mau relay set`, or in the app (Settings → Relays), as in
[Your own relay](#your-own-relay). A host built without the token says so when it starts on our
relay.

For local testing, `MAU_RELAY_URL` replaces our relays at run time on both sides (for example,
a relay started with `iroh-relay --dev`), and `MAU_RELAY_FALLBACK_URL` adds a second one after
it (only with `MAU_RELAY_URL`); no list is fetched then.

Ours are a list our servers hand out, so a relay is added, moved or taken out without a new
app or host (`core/src/relays.rs`). Each of our relays serves it at `/mau-push/v1/relays` (the
push server on the first, Caddy on the others), signed with a key kept off the repository
(`push/relays`, its public half `LIST_KEY`); phones and hosts fetch it at start and every six
hours (wall-clock time; sooner when a phone cannot find its host) from each of our relays in
turn, through the same pinned addresses as the relays themselves, keep the newest good one, and fall back to the list built in:
`relay.driftstatic.com` and `relay-ru.driftstatic.com` (`RELAY_URL`, `RELAY_FALLBACK_URL` in
`core/src/lib.rs`), with the same token. A list with a bad signature, or no newer than the one
in use, is ignored. To the person ours are one relay: a pairing code names none, and the app
lists them as one, "Mau relay". The host listens on the first; when the relay it is on has kept
it out for 30 s, a fresh look there finds no answer either and the next of ours lets it in, it
moves there with the same identity; away from the first it looks at the first every minute and
goes back once it answers twice in a row (`relay::Fallback` and `keep_on_ours` in
`host/src/relay.rs` and `host/src/main.rs`). A relay that leaves the list is left for the first
of the list that lets the host in. It never leaves a relay that turns it away (a wrong token,
the relay license), nor a relay of your own. Phones look for a host on ours on all of them, two
tries each, and keep looking first where they last found it. Apps from before look only on the
first, so they reach a host only while it is there.

To add a relay: run it (`relay/deploy`, or `relay/deploy-ru` on a shared server), give it a DNS
name, add it to `relay/relays.json` (its address and pinned IPv4) and run `push/relays publish`
(the `deploy` skill).

### The Mac host

```sh
cargo build --release -p mau-host
target/release/mau-host install   # run at login, link `mau`, show the pairing QR
```

`target/release/mau-host` alone serves in the foreground and prints the QR in the terminal.

### The iPhone app

```sh
scripts/build-ios-core            # mau-core for iOS → ios/MauCore.xcframework + ios/Generated/
cd ios && xcodegen generate       # ios/project.yml → Mau.xcodeproj
open Mau.xcodeproj
```

Before running it on a device, change the signing team (`DEVELOPMENT_TEAM`), the bundle
identifiers, the app group and the keychain group in `ios/project.yml`, the entitlements files,
and `ios/Crypt/PushKey.swift` to your own. Also change or remove the Aptabase App Key in
`ios/App/Telemetry.swift`, so your build's statistics don't go to the official app's.
Run `scripts/build-ios-core` again whenever `core/` changes (`PROFILE=dev` for a faster
debug build).

Without a push server of your own, everything works except notifications and Live Activity
updates from the computer.

### The Android app

It needs JDK 17 or later, the Android SDK with the NDK, `cargo install cargo-ndk` and
`rustup target add aarch64-linux-android` (`x86_64-linux-android` too for the emulator).

```sh
scripts/build-android-core        # mau-core for Android → android/app/src/main/{jniLibs,generated}
cd android && ./gradlew installDebug
(cd android && ./gradlew testDebugUnitTest)                     # unit tests on the JVM
ANDROID_SERIAL=<device> scripts/test-android                   # UI tests on a phone or emulator (ONLY=DemoTest)
```

The published app is in [RuStore](https://www.rustore.ru/catalog/app/com.relsett.mau) and, as `mau.apk`, on the host's GitHub release
(`https://github.com/relsett/mau/releases/latest/download/mau.apk`), built by
`scripts/release-host` and signed with the release key (`MAU_ANDROID_KEYSTORE`,
`MAU_ANDROID_KEYSTORE_PASSWORD`; without them `./gradlew assembleRelease` builds it unsigned).
A build signed with another key, a debug build too, cannot update it: Android asks to
uninstall first, which takes the pairing with it.

### Tests

```sh
cargo test --workspace -- --skip e2e::                       # Rust (e2e needs our relay's token and tmux)
(cd push && go test ./...)                                     # push server
cd ios && xcodebuild test -scheme Mau -only-testing:MauTests \
  -destination 'platform=iOS Simulator,name=<simulator>'       # app unit tests
scripts/test-ios                                               # UI tests against a local host and a fake agent
```

## Running your own relay and push server

Both run on one Linux server behind [Caddy](https://caddyserver.com), which terminates TLS.
The deploy scripts install them over SSH; they take the server from `MAU_DEPLOY_HOST`
(`user@host`) and the SSH key from `SSH_KEY` (default `~/.ssh/id_rsa`). They default to our
relay's domain: set `MAU_RELAY_DOMAIN` to yours (its DNS A record pointing at the server
first), and the Caddy site and systemd units get it from there (`relay/caddy-site`: its
`/mau/` paths redirect to the host releases of the repository named in `scripts/install.sh`,
and it stops a deploy while that has none; `MAU_SKIP_RELEASE_CHECK=1` skips the check). Phones and hosts are pointed
at a relay of yours as in [Your own relay](#your-own-relay), and at a push server of yours
through `PUSH_URL` (below).

**Relay** (`relay/`). `relay/deploy` downloads the official `iroh-relay` release (checksum
pinned), installs `config.toml` and the systemd units, adds the Caddy site, and opens UDP 7842
for QUIC address discovery. Who gets in is `MAU_RELAY_ACCESS`: `notes` or `enforce` asks our
push server about each device through a gate next to the relay (`mau-push access`,
`mau-relay-access.service`), which remembers the answers for a day; `token` takes the access
token alone (the deploy skill has the order). Anyone may try to connect, so what bounds it is
elsewhere: each client is capped at 4 MB/s (`config.toml`), Caddy lets through at most 4096
relay clients at once (`mau-relay.caddy`), and nftables at most 64 connections to TCP 443 at
once from one IPv4 address or IPv6 /64, for everything on 443, not only the relay
(`mau-relay.nft`: a table of its own that only rejects, so it opens nothing and leaves SSH
and the server's other rules alone; the deploy loads it and includes it from
`/etc/nftables.conf`, and running it again replaces it rather than adding to it). It makes the access token on first run in
`~/.config/mau/relay-token` (or `MAU_RELAY_TOKEN_FILE`): the same file the build reads. Its logs,
the push server's and Caddy's go to the journal namespace `mau` and are kept 14 days
(`relay/journald-mau.conf`; `journalctl --namespace=mau -u mau-relay`).

```sh
MAU_DEPLOY_HOST=user@your.server relay/deploy
```

Our second relay sits on a server that serves other sites too, so `relay/deploy-ru`
(`relay/deploy` with `MAU_RELAY_ONLY=1`) installs the relay alone: a Caddy site with neither the
push server nor the downloads (`mau-relay-only.caddy`), Caddy reloaded but never restarted and
its logs left where they are, no per-address limit on 443, and UDP 7842 let in by a unit of its
own (`mau-relay-udp.service`) instead of an edit of `/etc/nftables.conf`. It takes the first
relay's token and never makes one, and its gate asks the push server over HTTPS with the secret
`push/deploy` made (`~/.config/mau/relay-access-secret`).

**Push server** (`push/`, optional). `mau-push` signs APNs requests with your APNs key (`.p8`
from your Apple Developer account) for your app's bundle ID (`MAU_APNS_TOPIC`,
`MAU_APNS_TEAM_ID`), takes requests signed with each host's own key (hosts from before signing
send the relay token instead, and get small budgets), and rate-limits per host, device token
and client address. `push/deploy` builds it for linux/amd64, runs the tests, and installs
it next to the relay. For Android it sends through Firebase Cloud Messaging (HTTP v1) as a
Firebase service account (`MAU_FCM_KEY_FILE`, its JSON key); without one, Android phones get no
alerts. Android's purchases of the relay license (RuStore) are checked with RuStore's API under
its key (`MAU_RUSTORE_KEY_FILE`, `{"key_id":…,"private_key":…}`); without one, they wait.

```sh
MAU_DEPLOY_HOST=user@your.server push/deploy AuthKey_XXXXXXXXXX.p8   # first time
MAU_DEPLOY_HOST=user@your.server MAU_FCM_KEY=fcm-key.json push/deploy  # Android's key, once
MAU_DEPLOY_HOST=user@your.server MAU_RUSTORE_KEY=rustore-key.json push/deploy  # RuStore's, once
MAU_DEPLOY_HOST=user@your.server push/deploy                         # later updates
```

The host sends pushes to `<PUSH_URL>/v1/send` (`core/src/lib.rs`; or `MAU_PUSH_URL`), whichever
relay it uses.

## Privacy

- Your messages, transcripts, code, session titles and file paths stay on your iPhone and your
  computer. Between them they travel end-to-end encrypted, directly or through the relay, which
  cannot read them.
- Notifications are sealed on the computer; the push server and Apple carry only ciphertext.
- Dictation runs on the iPhone or on your computer unless you choose OpenRouter with your own
  key. The computer keeps neither the recording nor its text (unless you turn on Keep recordings).
- The app sends anonymous usage events (no identifiers, no content) to Aptabase in the EU;
  you can turn this off in Settings → Privacy ("Share anonymous statistics").

The full privacy policy: <https://relsett.github.io/mau/privacy.html>
([source](docs/privacy.html)).

## License

Mau is free software: you can redistribute it and/or modify it under the terms of the
[GNU Affero General Public License](LICENSE), version 3 or (at your option) any later version.

- **App Store permission.** An additional permission under section 7 of the AGPL lets copies
  be distributed through Apple's App Store, provided the full source of the distributed
  version is published under the AGPL: [APP-STORE-PERMISSION.md](APP-STORE-PERMISSION.md).
- **Contributions** need a signed Contributor License Agreement, which lets the author keep
  distributing Mau on the App Store: [CLA.md](CLA.md), [CONTRIBUTING.md](CONTRIBUTING.md).
- **Third-party software** in the app and the host, and its licenses:
  [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES) (also in the app: Settings → About → Licenses).

### Trademarks

The name "Mau" and the Mau app icon are not licensed under the AGPL or any other license in
this repository. If you distribute a modified version, or your own build, give it a different
name and your own icon. Saying that your fork is "based on Mau" is fine.
