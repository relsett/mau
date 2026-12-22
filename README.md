# Mau

[Русский](README.ru.md)

Mau controls the agents on your host from iPhone, Android, and Apple Watch. A single native app gives you Claude Code, Codex, Oh My Pi, and Antigravity CLI: read conversations, reply in them, approve edits, and start new ones.

Your harnesses keep running where they already live: Herdr, tmux, or Codex Desktop. Step away from the host, continue on the phone, come back, and pick up in the same window.

**[App Store](https://apps.apple.com/app/id6839684029)** · **[RuStore](https://www.rustore.ru/catalog/app/com.relsett.mau)** · [APK for Android](https://github.com/relsett/mau/releases/latest/download/mau.apk)

<img src="docs/img/00-hero.jpg" width="100%" alt="Herdr on the host and Mau on an iPhone showing the same three agent sessions">

## What you need

- A macOS or Linux host running agents in [Herdr](https://herdr.dev), tmux, or Codex Desktop.
- An iPhone or Android phone, plus an Apple Watch if you wear one.

If an agent runs in a plain terminal window, start it with `mau claude`, `mau codex`, or `mau agy`: the command wraps the process in tmux.

## Setup

Run on the host:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh
```

The script installs `mau-host`, sets up launch at login, and prints a QR code. Scan it in the app, and both devices recognize each other by their keys.

<img src="docs/img/01-zero-setup.jpg" width="100%" alt="Install mau-host, scan its QR code in Mau, and your agents appear on the phone">

## What it does

- Agent questions arrive as cards with buttons, and plans open as checklists you can approve with a tap.
- Waiting agents trigger a push notification. On iPhone the status stays on the lock screen in a Live Activity, and an Apple Watch buzzes.
- Voice replies run through Whisper on the iPhone or on the host, keeping recordings on your own devices.
- New sessions start from the phone too: pick a folder or a Herdr workspace, and the agent launches on the host.
- The host sends parsed messages and buttons while the phone caches history locally. Even on a weak connection, the whole thread opens and scrolls.
- Transport over iroh is built into the app: traffic starts through a relay and moves to a direct path as soon as a route appears. The link survives network changes, leaving the phone's VPN slot free for your own profile.
- Keys stay on your devices alone: the relay, push server, Apple, and Google forward encrypted packets.
- Adding a new harness or holder takes a `mau-host` update, while the mobile app stays as it is.

<img src="docs/img/03-keep-going-on-your-phone.jpg" width="100%" alt="Answering an agent's question from the phone">
<img src="docs/img/04-reply-by-voice.jpg" width="100%" alt="Replying by voice, transcribed on the iPhone">
<img src="docs/img/05-start-from-the-phone.jpg" width="100%" alt="Starting a new agent in a Herdr workspace from the phone">

## Where the agents run

[Herdr](https://herdr.dev) puts each agent in its own pane and marks the ones waiting for input. Mau mirrors the workspace order and statuses across both the terminal and desktop apps.

In tmux, `mau-host` finds agents in any pane and groups them by session. Codex Desktop works on macOS as well, sharing threads and approvals.

You can pair several hosts at once, such as a Mac and a Linux server, and see every session in one list.

<img src="docs/img/02-vibe-code-in-herdr.jpg" width="100%" alt="Claude Code, Codex, and Oh My Pi side by side in Herdr workspaces">
<img src="docs/img/06-back-at-the-laptop.jpg" width="100%" alt="In Herdr, an agent started from the phone running in its workspace">

## How Mau compares

Checked against each project's site on December 22, 2026. If something is off, please [open an issue](https://github.com/relsett/mau/issues).

| Project | How agents run | Mobile and network | Price | License |
|---|---|---|---|---|
| **Mau** | As before: Herdr, tmux, Codex Desktop | Chat with buttons, voice, Apple Watch; iroh | Free. Our relay after 14 days: $9.99 once | AGPL |
| [Moshi](https://getmoshi.app) | In a terminal over SSH or mosh | Terminal, chat in Pro, voice, Watch; Tailscale or tunnel | Free tier. Pro $14.99/mo or $199 once | Closed |
| [Happy](https://happy.engineering) | In Happy's app or via `happy` | Chat, voice; E2E relay | Free. Voice paid after 20 min/mo | MIT |
| [Paseo](https://paseo.sh) | Under Paseo's daemon, can import a terminal session | Chat, voice; E2E relay or Tailscale | Free | Apache 2.0 |

Moshi is built around a mobile terminal over SSH or mosh, with a chat view in Pro. Happy and Paseo are open source too, and they start agents under their own wrappers. Mau attaches to the harnesses you already run.

### When Claude or Codex is enough

For a single agent, the built-in clients do the job. [Remote Control](https://code.claude.com/docs/en/remote-control) drives Claude Code under a Claude subscription, routing traffic through Anthropic's servers. [Mobile ChatGPT](https://learn.chatgpt.com/docs/remote-connections) shows Codex sessions from the desktop app via OpenAI's relay. Mau helps once you run several harnesses side by side and want them in one list.

## Why

My setup brings several harnesses together inside Herdr. I liked the native remote control in Codex and Claude, though each one lives in its own app. At the time, Moshi was the best fit for that workflow.

Networking fell on me back then: Moshi added its own tunnel later, in version 4.8. Tailscale was out because it takes the phone's VPN slot, and I refused to keep switching profiles.

To reach a home host behind NAT, I set up FRP: `frps` ran on a server with a public IP, `frpc` dialed out to it from the Mac, and the phone connected to the agents through that proxy.

In practice, mosh lagged, and reading a long session over a weak link was rough: it syncs only the visible screen, so scrolling stalls on the round trip. Moshi has a chat view too, though I found its layout confusing and the buttons tiny.

So I built Mau around my own setup. I use it every day on iPhone, Android, and Apple Watch, and put the code out in the open.

## Pricing

The app and notifications are free. Our relay includes a 14-day trial; after that, a one-time purchase of $9.99 on the App Store or 1000 ₽ in RuStore covers up to 20 devices. Hosting `iroh-relay` yourself leaves the server as the only cost (see [Your own relay](#your-own-relay)).

## Open source

The whole project lives in this repository under the [AGPL](LICENSE): the mobile apps, `mau-host`, relay configs, and the push server. You can read the source, build it yourself, and deploy it on your own infrastructure.

Contributors and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for the details.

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

### Pairing

`mau pair` on the host prints a QR code that the phone scans once. That code carries a one-time secret valid for 3 minutes; after that, both sides know each other by their keys.

`mau pair` waits and prints which phone connected. `mau phones` lists paired devices, and `mau forget` removes one.

### The link

Phone and host communicate over [iroh](https://github.com/n0-computer/iroh) using QUIC encrypted end to end between their keys. Every link starts through a relay, the only discovery path even on the same network.

Once connected, iroh probes for a direct path on the local LAN or via hole punching and shifts traffic there when one works. Otherwise packets keep moving through the relay, which forwards ciphertext it cannot read.

Our service runs two relays in different datacenters presented as one. The host listens on the first and moves to the second while the first is unreachable, while the phone checks both.

### The host

`mau-host` finds agents in Herdr (the terminal app and the desktop one), in plain tmux panes and in Codex Desktop threads. It reads their transcripts and the hooks of Claude Code and Codex to track state, and types messages you send straight into the pane.

### Notifications

When an agent finishes or asks a question, the host seals the alert with a key held only by your phone (AES-256-GCM) and sends it to the push server. That server forwards it to Apple's push service (APNs) or, on Android, to Firebase Cloud Messaging.

The iOS notification extension or the Android app decrypts it on arrival. The push server, Apple, and Google see only ciphertext.

### Dictation

Speech recognition runs in three ways:

- On the iPhone with WhisperKit (`mau-host` fetches the model from Hugging Face and streams it to the phone over the Mau link).
- On the host with whisper.cpp, where the phone uploads audio over the Mau link and `mau-host` transcribes it using Metal on Apple silicon or the CPU on Intel Macs and Linux.
- Through OpenRouter with your own API key.

For host-side Whisper, `mau-host` downloads large-v3 turbo (a single 874 MB file, pinned and verified against its SHA-256) on the first dictation into `~/Library/Application Support/Mau/Models` on macOS or `~/.local/share/mau/models` on Linux. The model uses about 1 GB of memory while loaded and unloads after 10 minutes of idle time. On Intel Macs and Linux it requires AVX2 (x86_64) or ARMv8.2 with dot product (arm64).

### Repository layout

| Directory | Contents |
|---|---|
| `ios/` | iPhone app, notification and Live Activity extensions, Apple Watch app (SwiftUI) |
| `android/` | Android app (Kotlin, Compose) |
| `core/` | `mau-core`: Rust protocol and iroh client, linked into the mobile apps via UniFFI |
| `host/` | `mau-host`: companion daemon on the host (Rust) |
| `relay/` | Configuration and deploy scripts for the iroh relay |
| `push/` | `mau-push`: Go push server for APNs and FCM with its deploy script |
| `vendor/` | Patched copies of `iroh` and `netdev` (see `MODIFIED.md` in each) |
| `scripts/` | Build, release, test, and notice-generation scripts |
| `docs/` | GitHub Pages website: landing page, privacy policy, screenshots |

## Installing the host

`mau-host` runs on macOS 11 or newer (Apple silicon or Intel) and on x86_64 or arm64 Linux with systemd, including remote servers over ssh, alongside Herdr or tmux:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh
```

The installer places `mau-host` in `~/.local/bin` (signed and notarized on macOS, verified against our signature with `ssh-keygen` on Linux), links `mau`, sets up startup at login (launchd on macOS, a systemd user unit kept running after logout on Linux), and displays the pairing QR code. Scan the code in the app, or copy and paste the line underneath.

Add extra hosts from the app via Settings → Computers → Add computer, running `mau-host pair` on each machine. Set `MAU_LANG=ru` before `sh` for Russian host notifications. Binaries come from this repository's [releases](https://github.com/relsett/mau/releases), and rerunning the same line updates an existing install.

Mau picks up agents already running in Herdr or any tmux pane, leaving your workflow intact. Outside both holders, `mau claude`, `mau codex`, or `mau agy` (Antigravity CLI) opens a new tmux session named after the current folder and passes through the usual arguments. Inside tmux or Herdr those wrappers launch the agent directly.

On macOS, grant `mau-host` Full Disk Access so the phone can open files agents leave in Documents, Desktop, or Downloads: open System Settings → Privacy & Security → Full Disk Access and add `~/.local/bin/mau-host` with `+`. Processes started by launchd are blocked from those folders silently by default.

### Your own relay

Our relay has a 14-day free trial followed by a one-time purchase, while running your own is free. The app and the host use our relay unless you pick your own. Any `iroh-relay` 1.x server with a TLS certificate (which it can obtain through ACME) works, with or without an access token.

To switch from the app, open Settings → Relays → Add relay so the phone verifies access, then assign it to a host under Computers. The daemon verifies connectivity, moves there, and the phone follows. You can also manage relays from the host:

```sh
mau relay                                   # which relay it listens on
mau relay set relay.example.com --token     # move there, asking for its token (the running host follows)
mau relay reset                             # back to ours
```

Passing `--token -` reads the secret from stdin, and `MAU_RELAY_TOKEN_INPUT` supplies it via the environment for scripts. Passing `--token T` works too, though it exposes the value in `ps`.

A host on a custom relay embeds that address in its pairing code, so scanning points the phone there for that host alone. Add the address under Relays to discover other hosts on it or move them over. Another paired phone finds a moved host automatically once that relay sits in its list; otherwise scan the new code. You can remove our relay from the list in the app. Push alerts continue traveling through our push server as sealed ciphertext.

## Building from source

Building the full stack requires an Apple-silicon Mac with:

- Xcode 26 or later
- Rust via [rustup](https://rustup.rs) with iOS targets: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`
- [XcodeGen](https://github.com/yonaskolb/XcodeGen), tmux, and CMake (for building whisper.cpp in the host): `brew install xcodegen tmux cmake`
- Go (required only for the push server)

### The relay

Our relays admit a device during its free trial or under a license by asking our push server about each endpoint (see the relay license in [FEATURES.md](FEATURES.md)). Until enforcement turns on, they accept an access token kept outside this repository. `core/build.rs` embeds it into official builds from `MAU_RELAY_TOKEN` or `~/.config/mau/relay-token`.

A build compiled without that token behaves identically except that our relay turns it away. Start your own server (see below) and select it with `mau relay set` or in the app under Settings → Relays, as described in [Your own relay](#your-own-relay). A host built without the token logs a notice when starting against ours.

For local testing, `MAU_RELAY_URL` overrides our relays at run time on both sides (for example, pointing to `iroh-relay --dev`), and `MAU_RELAY_FALLBACK_URL` appends a second endpoint when `MAU_RELAY_URL` is set. No remote list is fetched in that mode.

#### Dynamic relay list and failover

Our servers publish a signed relay list (`core/src/relays.rs`) so endpoints can be added, moved, or retired while existing apps and hosts stay unchanged:

- Each of our relays serves the list at `/mau-push/v1/relays` (via the push server on the first, Caddy on the others), signed by an off-repo key (`push/relays`, public half `LIST_KEY`).
- Phones and hosts fetch it at startup and every 6 hours of wall-clock time (sooner when a phone cannot reach its host) from each of our relays in turn through their pinned addresses, keeping the newest valid copy and falling back to the built-in list: `relay.driftstatic.com` and `relay-ru.driftstatic.com` (`RELAY_URL`, `RELAY_FALLBACK_URL` in `core/src/lib.rs`), with the same token. A list with an invalid signature, or no newer than the one in use, is ignored.
- In the UI our relays appear as a single entry ("Mau relay"), and pairing codes omit them.
- The host listens on the primary relay. After 30 s of being shut out, if a fresh check gets no response and the next entry admits it, the daemon moves there under the same identity (`relay::Fallback` and `keep_on_ours` in `host/src/relay.rs` and `host/src/main.rs`). While away, it pings the first one every minute and returns once it answers twice in a row.
- If a relay drops off the list, the host moves to the first listed one that admits it. It stays put when turned away by a wrong token or relay license, and never leaves a user-configured relay.
- Phones try every relay on our list once (twice behind a VPN), always starting where they last found the host. Older apps check only the first relay and reach a host only while it sits there.

To add a relay: deploy it (`relay/deploy`, or `relay/deploy-ru` on a shared server), assign a DNS name, add its address and pinned IPv4 to `relay/relays.json`, and run `push/relays publish` (see the `deploy` skill).

### The Mac host

```sh
cargo build --release -p mau-host
target/release/mau-host install   # run at login, link `mau`, show the pairing QR
```

Running `target/release/mau-host` on its own serves in the foreground and prints the QR code in the terminal.

### The iPhone app

```sh
scripts/build-ios-core            # mau-core for iOS → ios/MauCore.xcframework + ios/Generated/
cd ios && xcodegen generate       # ios/project.yml → Mau.xcodeproj
open Mau.xcodeproj
```

Before deploying to a physical device, replace the signing team (`DEVELOPMENT_TEAM`), bundle identifiers, app group, and keychain group in `ios/project.yml`, the entitlements files, and `ios/Crypt/PushKey.swift`. Change or strip the Aptabase App Key in `ios/App/Telemetry.swift` so your build's statistics stay separate from the official app.

Rerun `scripts/build-ios-core` after any edit in `core/` (pass `PROFILE=dev` for a faster debug build). Without your own push server, everything works except notifications and Live Activity updates from the host.

### The Android app

Android builds need JDK 17 or later, the Android SDK with the NDK, `cargo install cargo-ndk`, and `rustup target add aarch64-linux-android` (add `x86_64-linux-android` for the emulator). Notifications come through Firebase: the build reads `google-services.json` from `MAU_GOOGLE_SERVICES` or `~/.config/mau/google-services.json`, and builds an app with no notifications when the file is missing.

```sh
scripts/build-android-core        # mau-core for Android → android/app/src/main/{jniLibs,generated}
cd android && ./gradlew installDebug
(cd android && ./gradlew testDebugUnitTest)                     # unit tests on the JVM
ANDROID_SERIAL=<device> scripts/test-android                   # UI tests on a phone or emulator (ONLY=DemoTest)
```

Official releases ship on [RuStore](https://www.rustore.ru/catalog/app/com.relsett.mau) and as `mau.apk` on the GitHub host release (`https://github.com/relsett/mau/releases/latest/download/mau.apk`). `scripts/release-host` builds and signs it with the release key (`MAU_ANDROID_KEYSTORE`, `MAU_ANDROID_KEYSTORE_PASSWORD`; without them `./gradlew assembleRelease` produces an unsigned APK). A build signed with a different key, including debug builds, requires uninstalling the existing app first, which wipes its pairing.

### Tests

```sh
cargo test --workspace -- --skip e2e::                       # Rust (e2e needs our relay's token and tmux)
(cd push && go test ./...)                                     # push server
cd ios && xcodebuild test -scheme Mau -only-testing:MauTests \
  -destination 'platform=iOS Simulator,name=<simulator>'       # app unit tests
scripts/test-ios                                               # UI tests against a local host and a fake agent
```

## Running your own relay and push server

Both services run on one Linux server behind [Caddy](https://caddyserver.com) for TLS termination. The deploy scripts install them over SSH using `MAU_DEPLOY_HOST` (`user@host`) and `SSH_KEY` (default `~/.ssh/id_rsa`).

Set `MAU_RELAY_DOMAIN` to your domain with its DNS A record already pointed at the server, so the Caddy site and systemd units use it instead of our default. `relay/caddy-site` redirects `/mau/` paths to host releases for the repository named in `scripts/install.sh` and aborts a deploy when that repo has no release (`MAU_SKIP_RELEASE_CHECK=1` skips that check). Point phones and hosts at your relay as in [Your own relay](#your-own-relay), and at your push server via `PUSH_URL`.

### Relay

`relay/deploy` (under `relay/`) downloads the pinned official `iroh-relay` release, installs `config.toml` and systemd units, configures the Caddy site, and opens UDP 7842 for QUIC address discovery.

Access control is set by `MAU_RELAY_ACCESS`:

- `notes` or `enforce` checks each device against the push server through a local gate (`mau-push access`, `mau-relay-access.service`) that caches answers for a day.
- `token` accepts the shared access token alone (the `deploy` skill documents the rollout order).

Anyone may try to connect, so these limits bound it:

| Layer | Limit | Source |
|---|---|---|
| Per client | 4 MB/s | `config.toml` |
| Concurrent relay clients | 4096 | `mau-relay.caddy` |
| Concurrent TCP 443 connections per IPv4 or IPv6 /64 | 64 (applies to all traffic on 443) | `mau-relay.nft` |

`mau-relay.nft` uses a reject-only table that leaves SSH and existing firewall rules untouched. The deploy script loads it, includes it from `/etc/nftables.conf`, and replaces it cleanly on reruns.

On first run, `relay/deploy` generates the access token at `~/.config/mau/relay-token` (or `MAU_RELAY_TOKEN_FILE`), the same path the build reads. Logs from the relay, push server, and Caddy go to journal namespace `mau` with 14-day retention (`relay/journald-mau.conf`; view with `journalctl --namespace=mau -u mau-relay`).

```sh
MAU_DEPLOY_HOST=user@your.server relay/deploy
```

For a shared machine hosting other sites, `relay/deploy-ru` (`relay/deploy` with `MAU_RELAY_ONLY=1`) deploys the relay on its own. It installs `mau-relay-only.caddy` without push or download routes, reloads Caddy but never restarts it and leaves its logs where they are, omits the per-address 443 cap, and opens UDP 7842 via `mau-relay-udp.service` instead of editing `/etc/nftables.conf`. It takes the first relay's token and never makes one, and its gate queries the push server over HTTPS with the secret generated by `push/deploy` (`~/.config/mau/relay-access-secret`).

### Push server

The push server in `push/` is optional. `mau-push` signs APNs requests with your Apple Developer `.p8` key for your bundle ID (`MAU_APNS_TOPIC`, `MAU_APNS_TEAM_ID`), accepts requests signed by each host's key (older hosts send the relay token with tighter budgets), and rate-limits by host, device token, and client address.

`push/deploy` compiles `mau-push` for linux/amd64, runs the test suite, and installs it beside the relay. Android notifications use Firebase Cloud Messaging (HTTP v1) via a Firebase service account JSON key (`MAU_FCM_KEY_FILE`); omitting it disables Android alerts. RuStore relay-license purchases are verified against RuStore's API using `MAU_RUSTORE_KEY_FILE` (`{"key_id":…,"private_key":…}`); omitting it leaves those checks pending.

```sh
MAU_DEPLOY_HOST=user@your.server push/deploy AuthKey_XXXXXXXXXX.p8   # first time
MAU_DEPLOY_HOST=user@your.server MAU_FCM_KEY=fcm-key.json push/deploy  # Android's key, once
MAU_DEPLOY_HOST=user@your.server MAU_RUSTORE_KEY=rustore-key.json push/deploy  # RuStore's, once
MAU_DEPLOY_HOST=user@your.server push/deploy                         # later updates
```

Hosts deliver alerts to `<PUSH_URL>/v1/send` (`core/src/lib.rs`, overridable via `MAU_PUSH_URL`) regardless of which relay they use.

## Privacy

- Messages, transcripts, code, session titles, and file paths stay on your phone and host, traveling end-to-end encrypted directly or through a relay that cannot read them.
- Notifications are sealed on the host; the push server, Apple and Google carry only ciphertext.
- Dictation runs on the iPhone or host unless you select OpenRouter with your own key. The host discards both the recording and its transcript unless you enable Keep recordings.
- The app sends anonymous usage events (no identifiers, no content) to Aptabase in the EU; turn this off under Settings → Privacy ("Share anonymous statistics").

Full privacy policy: <https://relsett.github.io/mau/privacy.html> ([source](docs/privacy.html)).

## License

Mau is free software: you can redistribute it and/or modify it under the terms of the [GNU Affero General Public License](LICENSE), version 3 or (at your option) any later version.

- An additional permission under section 7 of the AGPL allows distribution through Apple's App Store when the full source of that release is published under the AGPL: [APP-STORE-PERMISSION.md](APP-STORE-PERMISSION.md).
- Contributions require a signed Contributor License Agreement so the author can keep distributing Mau on the App Store: [CLA.md](CLA.md), [CONTRIBUTING.md](CONTRIBUTING.md).
- Third-party software included in the app and host, along with its licenses, is listed in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES) and in the app under Settings → About → Licenses.

### Trademarks

The name "Mau" and the Mau app icon are not licensed under the AGPL or any other license in this repository. If you distribute a modified version, or your own build, give it a different name and your own icon. Saying that your fork is "based on Mau" is fine.
