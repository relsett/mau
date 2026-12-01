---
name: phone-test
description: Run Mau's UI tests and the app tour on the user's real, paired iPhone over Wi-Fi (and the Android tour on the user's Android phone over USB), read the app's trace, find hangs and crashes. Use whenever a UI change, a fix for a phone-only bug, or the regression needs checking on the device, and when asked to test "on the phone".
---

# Testing on the real iPhone

The phone is paired with this Mac (Developer Mode and UI Automation on) and is reached over
Wi-Fi; a cable works too. Install builds on it directly; don't wait for TestFlight.

## Run

```sh
scripts/phone-test [-b] <Class or Class/test> [ENV=VALUE ...]
scripts/phone-test -b MauPhoneTour SANDBOX_SUB=run12          # the whole tour
scripts/phone-test MauPhoneTour/testO_answerForm SANDBOX_SUB=run12
CONFIG=Debug scripts/phone-test -b MauPhoneTour/testN1_photo   # Debug-only test hooks
# several steps, one install: list them with commas (and the cleanup last)
scripts/phone-test -b MauPhoneTour/testN5_askedWhileAway,MauPhoneTour/testN3_continue,MauPhoneTour/testZ_cleanup SANDBOX_SUB=run12
```

Each run puts the app and the test runner on the phone again (about 50 MB over Wi-Fi), so a
change's steps go in **one** run, not one run each. The script ends with how long the build and
the tests took. When xcodebuild writes nothing for 5 minutes (`PHONE_QUIET`; an app that never launched:
"Failed to get launch progress") it stops it and says `STUCK`: run again.

`-b` builds first (needed after any code change). The script builds Release with testability,
runs, pulls the trace, kills a hung app, and leaves everything in `build/phone/<name>/`:
`xcode.log`, `result.xcresult`, `trace.txt`, `shots/` and `sheets/` (screenshots side by
side). Look at the sheets for the screens you changed.

If the phone isn't found, set `PHONE_UDID` (from `xcrun devicectl list devices`).

## Rules

- **The phone's sessions are the user's live agents.** Tests only scroll and read them.
  Anything that types, sends, stops or renames runs in a session the tour opens in
  `~/mau-sandbox/<SANDBOX_SUB>` and `testZ_cleanup` closes. A new `SANDBOX_SUB` makes Claude
  ask its folder-trust question again; the tour answers it.
- The phone must stay unlocked with Auto-Lock off. "Not authorized for performing UI testing
  actions", "Authentication cancelled" or "Timed out while enabling automation mode" mean it
  locked or someone touched it: ask the user to unlock it and run again.
- A host change reaches the phone only after `scripts/local-host`.

## When something goes wrong

- **Hang**: `trace.txt` says "main thread silent for N s"; the script kills the app after 5 s.
  The lines before it show what the app was doing (scrolling, touches, `res cpu=… mem=…`).
- **Crash or CPU report**:
  `xcrun devicectl device info files --device <UDID> --domain-type systemCrashLogs`; symbols
  are in `~/Library/Developer/Xcode/iOS DeviceSupport/`.
- **Copies from the phone crawl for minutes**: CoreDevice is wedged by an interrupted copy:
  `pkill -f CoreDeviceService`.
- **xcodebuild hangs after the run**: the script stops it once the summary line appears.
- The trace by hand: launch with `MAU_TRACE=1`, then
  `xcrun devicectl device copy from --device <UDID> --domain-type appDataContainer --domain-identifier com.relsett.mau --source Documents/trace.txt --destination trace.txt`.

## Writing a tour step

Tour steps live in `ios/UITests/MauPhoneTour.swift`, ordered by name (`testA_…`,
`testN3_…`). Take a `shot("name")` on every screen worth looking at. Write only inside the
sandbox session the step opens, and close it.

## Android

The owner's Android phone (USB, "Stay awake" on, no secure lock) runs the same kind of tour,
`android/app/src/androidTest/java/com/relsett/mau/PhoneTour.kt`, against this Mac:

```sh
scripts/phone-test-android -b run=and3                         # the whole tour
scripts/phone-test-android testD_sandboxClaude,testZ_cleanup run=and3
scripts/phone-test-android pair                                # a code on the phone's clipboard
```

It pairs under the app's test identity with a code of this Mac's (kept in
`~/.config/mau/android-tour-ticket`; `FRESH=1` takes a new one), so the owner's pairing,
drafts, outbox and list stay as they were. Steps: A the list (tabs, a group folded and back, a
long press, Settings, Voice, Relays, Computers), B New session looked at and cancelled, C the
Mac's first sessions read (header, settings, steps, changes, `/` and `@` typed and cleared, never
sent), D a Claude session in `~/mau-sandbox/<run>` (trust question, a queued message, a question
form, a file and its card, files, settings, a dictation through `MAU_FAKE_DICTATION`, the attach
menu, Stop, then renamed and closed from the list), Z whatever is left in the sandbox closed.
Out in `build/phone-android/<name>/`: `tour.log` (notes), `am.log`, `shots/`. The script closes
any Herdr pane still open in the run's folder.

- Install with `adb install -r` only, never uninstall: a new install of `com.relsett.mau` (or its
  test package) brings Xiaomi's "Install via USB" prompt, which only the owner can tap, and takes
  the pairing with it.
- This Mac's path to the relay drops for minutes at a time: a step that notes "the Mac did not
  answer" or a reply that never came is worth one more run before it is a bug.
- `scripts/phone-test-android pair` puts a fresh code on the clipboard; on the phone, Mau → Scan
  QR → Paste code pairs the owner's own identity.
