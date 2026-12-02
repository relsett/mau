---
name: deploy
description: Deploy Mau's server side and Mac host: the iroh relay, the push server (APNs, FCM), the mau-host release on GitHub (with the Android APK), and the local host this Mac's phone uses. Use when the user asks to deploy, release the host, or update the relay or push server; and to know what has to go out, and in which order, for a change.
---

# Deploying

Only when the user asks. Deploy from main, after the change reached it in a release: the full
regression (the `regression` skill) passed on develop and develop was merged into main. Settings (`MAU_DEPLOY_HOST`, signing, notarization keys) come from
`~/.config/mau/release.env`; source it first. If `MAU_DEPLOY_HOST` isn't set there, ask the
user for the server (the relay and push server need it; the host release does not).

## What goes where

| Changed | Deploy | Who runs it |
|---|---|---|
| `relay/` | `relay/deploy` | every phone and Mac |
| `push/` | `push/deploy` (`DRY_RUN=1` first) | every Mac's alerts |
| `host/` | `UPLOAD=1 scripts/release-host` (version bumped first) | everyone who runs the install line |
| `android/`, `core/` | the same release: it carries `mau.apk` (host version and `versionCode` bumped first) | Android users who download it again |
| `host/` (this Mac) | `scripts/local-host` | the user's own phone |
| `ios/`, `core/` | the `testflight` skill | TestFlight testers |

## Order

Server first, then host, then app: relay → push server → host → app. A newer side must
keep working with an older other side, since users update the app and the host at
different times. If a change can't, stop and tell the user before deploying anything.

## Steps

```sh
set -a; source ~/.config/mau/release.env; set +a   # exported: the scripts and Gradle read them
relay/deploy                          # when relay/ changed
DRY_RUN=1 push/deploy && push/deploy  # when push/ changed; keeps the APNs and FCM keys on the server
# Android's FCM key, first time or new: MAU_FCM_KEY=~/.config/mau/fcm-service-account.json push/deploy
UPLOAD=1 scripts/release-host         # build, sign, notarize, publish the GitHub release host-v<version>
(cd ../mau-develop && scripts/local-host)   # put develop's host back on this Mac (release-host rewrites dist/)
```

The host's download is the GitHub release `host-v<version>` of this repository (`version` in
`host/Cargo.toml`), marked latest, with the archives, their `.sha256` and `.sig`, and
`install.sh` pinned to that release; people run
`curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh`.
`release-host` needs `gh` signed in, a clean checkout of a commit in main, and a version
whose tag does not exist yet: bump `version` in `host/Cargo.toml` in a pull request first.
Without `UPLOAD=1` it builds `dist/` and publishes nothing. It touches no server; the old
address (`/mau/` on the relay's domain) only redirects to the latest release
(`relay/mau-relay.caddy`, put on the server by `relay/deploy` and `push/deploy` through
`relay/caddy-site`, which stops them while the latest release cannot be downloaded). Downloads
work only while the repository is public. The first time, the order is: the repository
public, then the release, then `relay/deploy` (until then the server's old `/mau/` files keep
serving the old install line). Keep GitHub's immutable releases on for the repository
(Settings → General → Releases), so nobody can swap a published release's `install.sh` or
archives.

The same release carries the Android app, `mau.apk` and `mau.apk.sha256`
(`https://github.com/relsett/mau/releases/latest/download/mau.apk`, linked from the site), built
first. Never publish it as a release of its own: that one would become latest, and the install
line would stop working. Bump `versionCode` in `android/app/build.gradle.kts` when the app
changed. It is signed with `~/.config/mau/android-release.jks` (PKCS12, key `mau`;
`MAU_ANDROID_KEYSTORE` and `MAU_ANDROID_KEYSTORE_PASSWORD` in release.env), and release-host stops
unless the APK carries that key's certificate alone (`APK_CERT`). The key is for good: an APK
signed with another cannot update the installed app, so people would have to uninstall it
and pair again. Keep the backup (`android-release.jks.bak-*` next to it, and one off this Mac);
never print, commit or copy the password. With `UPLOAD=1` the APK is required: no key, no
Android SDK or no `google-services.json` stops it before the build. The site's Android link
(`docs/index.html`, served from main) finds the APK only once a release carries it: the first
time, publish the release right after the merge into main.

`scripts/release-host` signs the Linux archives with `~/.config/mau/host-signing-key`
(`MAU_HOST_SIGNING_KEY` for another path) and stops if that key is not the one `install.sh`
carries (`SIGNER`). The key is not in the repo: without it, ask the user for their backup;
a new key means a new `SIGNER` in `install.sh`, merged first.

Each script says in its header what it touches on the server; read it before the first run.
The relay and push scripts end with a health check ("OK https://…"); a failure prints the
service's log. After that, check the real path: the phone connects to the Mac and gets a
notification.

Tell the user in one line what went out and whether the check passed.
