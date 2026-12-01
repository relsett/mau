# Contributing to Mau

Thank you for helping. Bug reports, ideas and pull requests are all welcome; for anything
larger than a fix, open an issue first so we can agree on the approach before you spend time
on it.

## The Contributor License Agreement

Mau is published under the GNU AGPL v3 or later, and its author also sells the iPhone app on
the App Store. To keep doing that with your changes in it, the author needs a license to your
contribution that goes beyond the AGPL. So before a pull request can be merged, you sign the
[Contributor License Agreement](CLA.md) once:

1. Open the pull request. The CLA bot comments on it.
2. Reply with exactly this comment:

   > I have read the CLA Document and I hereby sign the CLA

The signature covers your later pull requests too. You keep the copyright in your work.

## Building and testing

The [README](README.md#building-from-source) has the details. In short:

```sh
cargo build -p mau-host                       # the Mac host
scripts/build-ios-core                        # mau-core for iOS (PROFILE=dev for a debug build)
cd ios && xcodegen generate && open Mau.xcodeproj
```

Builds don't need our relay's token (`MAU_RELAY_TOKEN` or `~/.config/mau/relay-token`); without
it a build only can't use our relay. Before you open a pull request, run what covers your change:

```sh
cargo test --workspace -- --skip e2e::
(cd push && go vet ./... && go test ./...)
cd ios && xcodebuild test -scheme Mau -only-testing:MauTests -destination 'platform=iOS Simulator,name=<simulator>'
scripts/test-ios                              # UI tests: a local host, tmux and a fake agent
scripts/test-watch                            # the watch's UI tests against a demo phone
```

CI runs the Rust and Go tests on every pull request.

## Code style

Follow the code around your change: match its naming, structure and comment style rather than
bringing in a new one.

- **Rust**: `cargo fmt` defaults, `anyhow` for errors, no new dependency without a reason.
- **Swift**: Swift 6 with strict concurrency, SwiftUI, no new Swift packages without a reason.
- **Go** (`push/`): `gofmt`, the standard library only.
- **Comments** say why, not what, in plain sentences.
- **Strings** shown in the app go through `Localizable.xcstrings`, with a Russian
  translation if you can.

### Words on screen: as little as possible

The app follows Japanese minimalism (kanso: say it with less; ma: leave empty space alone).
Every element must earn its place.

- **No helper text.** No subtitles under toggles, no footers, no "so you can…" captions, no
  explanations of what a setting does. The label alone carries the meaning; if it can't,
  rename it.
- **Speak only when something is wrong.** A message appears only when the person has to act:
  one short line saying what is wrong, and the button that fixes it. Never as a precaution.
- **One screen, one action.** The guide's pages and each settings section do one thing.
- **Short labels.** One or two words. No exclamation marks, no marketing voice.
- **Minimal is not telegraphic.** Write the way a person speaks: short, but whole natural
  sentences, with articles and verbs ("Our relay is free for 14 days", not "Our relay: 14 days free").
  Read it aloud. Buttons say what they do, verb and object, in sentence case ("Scan QR code",
  "Send to computer").
- **Nothing new by default.** Before adding a control, a line of text or a menu item, ask
  whether the app works without it. Usually it does.
- **English and Russian equally short.** The Russian is natural Russian, not a word-for-word
  translation.
- Some lines stay because App Review needs them, kept as short as they can be: the price of
  our relay on the pairing screen, the OpenRouter disclosure, the purchase and Restore, the
  privacy policy.
- **Privacy**: nothing that leaves the phone or the Mac may carry a message, a transcript, a
  title, a path or an identifier. A new analytics event takes only enumerated or bucketed
  properties (see `ios/App/Telemetry.swift`), and goes into the privacy policy in `docs/`.
  The one exception is our relay's license (`push/license.go`): the phone sends our server its
  own and its hosts' public keys and the App Store's transaction, and the privacy policy says
  what the server keeps of them.
- **Dependencies**: if you add or update one, run `scripts/third-party-notices` and commit the
  new `THIRD_PARTY_NOTICES`.

Commits: a short imperative title, and a body that says why the change is needed.

## Name and icon

Forks are welcome under the AGPL, but the name "Mau" and its icon are not licensed with the
code: a fork you distribute needs its own name and icon.
