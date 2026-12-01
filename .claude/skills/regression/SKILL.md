---
name: regression
description: Full regression of Mau before a release, and the release itself (develop into main): Rust, Go and iOS unit tests, all UI tests on the simulator, Android's tests, and the whole app tour on the real iPhone when it is reachable. Use before a TestFlight build or a deploy, when asked to make a release or a stable version, or to check that nothing broke. A single pull request runs only its own tests (the `feature` skill).
---

# Full regression

Run everything, not just the part you changed: in this repo a change on one side (host,
core, app) keeps breaking another. It runs before a release, on `develop` (a pull request
runs only its own tests); when it is green, `develop` goes into `main` (Release, below).
Run it in an up-to-date develop checkout (`../mau-develop`, `git pull --ff-only`) that has all
of main in it: `git merge-base --is-ancestor origin/main origin/develop`. If it hasn't (a fix or
a "Build N" bump on main not brought back yet), merge main into develop by a pull request
first (`gh pr create --base develop --head main`), so what is tested is what main will be. Afterwards close every sandbox pane the tour left in Herdr. Each step ends in pass or fail; keep the last lines of each output as evidence.

## 1. Rust and Go

```sh
cargo test --workspace -- --skip e2e::
(cd push && go vet ./... && go test ./...)
```

If the change touches the link, pairing or transfers (`core/src`, `host/src/server.rs`,
`vendor/`), also run `cargo test -p mau-host e2e -- --nocapture` (network, tmux, the real
relay token).

## 2. iOS on the simulator

```sh
scripts/build-ios-core && (cd ios && xcodegen generate)
cd ios && xcodebuild test -scheme Mau -only-testing:MauTests \
  -destination "platform=iOS Simulator,name=$(xcrun simctl list devices available | grep -m1 -oE 'iPhone [^(]+' | sed 's/ *$//')"
scripts/test-ios    # all UI tests against a local debug host, tmux and a fake agent
scripts/test-watch  # the watch's UI tests against the demo phone; look at build/watch/shots
```

## 2b. Android

```sh
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home}
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk}
scripts/build-android-core  # arm64: phones and Apple-silicon emulators (EMULATOR=1 adds x86_64)
(cd android && ./gradlew -q testDebugUnitTest)
scripts/test-android        # on the phone or an emulator (ANDROID_SERIAL); never uninstalls
```

## 3. The real iPhone

Check that it is there: `xcrun devicectl list devices` shows a physical iPhone as
`available` or `connected`. If it is:

1. If the change touches `host/`, install this branch's host first: `scripts/local-host`.
2. Ask the user to keep the phone unlocked with Auto-Lock off, and not to touch it.
3. Run the tour: `scripts/phone-test -b MauPhoneTour SANDBOX_SUB=run<N>` (a new `<N>` each
   time). The `phone-test` skill covers failures, hangs and Debug-only steps.
4. Look at the screenshots of the screens the change touches (`build/phone/MauPhoneTour/sheets/`)
   and say what you saw.

If the phone is not reachable, say so plainly in the report ("not checked on the phone") and
ask the user whether to merge anyway. Don't count the simulator as a substitute for UI
changes: it runs a different iOS and has missed real bugs.

## Known failures (not regressions)

- `test12_renameAndClose` fails on the iOS 27 simulator, on old commits too.
- `test24_newsWhileDraggingWaits` is flaky when the Mac is under load: rerun it alone before
  calling it a failure
  (`ONLY=-only-testing:MauUITests/MauUITests/test24_newsWhileDraggingWaits scripts/test-ios`).

When a failure is new, compare with main (run the same test from the main checkout) before
deciding whose it is: main is the last release. Add a new known flake here only after it has
failed on main too.

## The report

A short table, one line per step: pass / fail / not run (and why), the counts
("Executed 40 tests, with 0 failures"), and for the phone what you looked at. Post it as a
comment on the PR (`gh pr comment <n> --body-file …`).

## Release: develop into main

Only when every step passed (or the user accepted what failed), and the user asked for a
release:

```sh
gh pr create --base main --head develop --title "Release $(date +%Y-%m-%d)" --body-file <the report>
gh pr merge <n> --merge          # never --delete-branch: develop stays
```

Then `main` is the stable version: TestFlight builds and deploys come from it (the
`testflight` and `deploy` skills, again only when asked).
