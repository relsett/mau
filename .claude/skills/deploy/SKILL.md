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
| `relay/` | `relay/deploy` (the second: `relay/deploy-ru`) | every phone and Mac |
| `relay/relays.json` (our relays) | `push/relays publish` | every phone and Mac, at their next fetch (every 6 h while awake) |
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
# RuStore's API key (Android's purchases), first time or new: MAU_RUSTORE_KEY=~/.config/mau/rustore-key.json push/deploy
UPLOAD=1 scripts/release-host         # build, sign, notarize, publish the GitHub release host-v<version>
(cd ../mau-develop && scripts/local-host)   # put develop's host back on this Mac (release-host rewrites dist/)
```

## Our relays' license

Who may use our relays is the push server's word (`push/license.go`): a device in its 14-day
trial, or under a license (a purchase, a grant, or the group of a device that has one). Each
relay asks it through a gate next to it (`mau-push access`, `relay/mau-relay-access.service`),
the first locally, the others over HTTPS with `~/.config/mau/relay-access-secret` (made by
`push/deploy`, never printed or committed). One switch, `MAU_RELAY_ACCESS`, in all three scripts;
unset, each keeps what its server has:

| `MAU_RELAY_ACCESS` | relays (`relay/deploy`, `relay/deploy-ru`) | push server (`push/deploy`) |
|---|---|---|
| `token` | the shared token, nobody asked (as before) | `MAU_RELAY_ENFORCE=0` |
| `notes` | ask the server through the gate, no token | `MAU_RELAY_ENFORCE=0`: devices noted, everyone in |
| `enforce` | the same as `notes` | `MAU_RELAY_ENFORCE=1`: past the trial without a license, out |

Turn it on in this order, each stage only when the user asks, and tell them what each did:

1. **Ship the apps and hosts** that know of it: the host names its phones to the server (a host
   release, `UPLOAD=1 scripts/release-host`, with the Android APK that shows where the phone
   stands), and the iOS app as usual. Older apps and hosts keep working: they just don't bring
   their phones into a license.
2. **Notes only**, for a few days: the push server first (the relays check it answers them), then
   each relay.
   ```sh
   set -a; source ~/.config/mau/release.env; set +a
   DRY_RUN=1 push/deploy && MAU_RELAY_ACCESS=notes push/deploy
   MAU_RELAY_ACCESS=notes relay/deploy
   MAU_DEPLOY_HOST=$MAU_DEPLOY_HOST_RU MAU_RELAY_ACCESS=notes relay/deploy-ru
   push/license list <id from `mau license`>   # the relays ask: "trial ends …, last seen today"
   ```
   Each relay script ends with `OK https://… (… access: notes)`. Leave it so for a few days, so that
   the devices in use are noted (20 new a minute) before anyone is kept out.
3. **Grant the owner's licenses**: `mau license` on each of the owner's computers prints its id; a
   grant to a computer reaches its phones (the host names them within the hour; `mau license` on
   it does at once).
   ```sh
   push/license grant <computer id>               # for good; or: push/license grant <id> 2027-06-30
   push/license list                               # every license and its devices
   push/license revoke <id>                        # a grant ends, its whole group with it
   ```
4. **Enforce**: only the push server changes.
   ```sh
   MAU_RELAY_ACCESS=enforce push/deploy
   ```
   Back: `MAU_RELAY_ACCESS=notes push/deploy` (everyone in again at once). In an emergency
   (the push server down for long), `MAU_RELAY_ACCESS=token relay/deploy` (and `relay/deploy-ru`)
   puts the shared token back on a relay.

Meanwhile, when the push server cannot be asked, a gate lets in the devices the server let in
within the day and no one new (in notes only, everyone). A new relay deployed with
`relay/deploy-ru` (or `relay/deploy`) asks the server from the start; `push/relays publish` only
after that.

## Our relays' list

Ours are a list phones and hosts fetch from each of our relays
(`https://<relay>/mau-push/v1/relays`, `core/src/relays.rs`): adding, moving or taking out a
relay needs no app or host release. The list to publish is `relay/relays.json` (address with a
trailing `/`, pinned IPv4, optionally a token: the list is public). It is signed with
`~/.config/mau/relay-list-key` (Ed25519 seed, hex; never print, commit or copy it; keep a backup
off this Mac, as for the host signing key); its public half is `LIST_KEY` in
`core/src/relays.rs`, and `push/relays` stops if they differ. A lost key means a new `LIST_KEY`,
merged and shipped in new apps and hosts before a list signed with the new key is taken.

```sh
set -a; source ~/.config/mau/release.env; set +a
push/relays check                                 # sign relay/relays.json, check it; touches nothing
MAU_DEPLOY_HOST_RU=user@relay-ru push/relays publish   # put it on both servers, check each relay serves it
push/relays show                                  # what each of our relays serves now
```

`publish` writes `/opt/mau-relays/relays.json` on `MAU_DEPLOY_HOST` (the push server serves it)
and `MAU_DEPLOY_HOST_RU` (Caddy serves it), or on each of `MAU_RELAYS_HOSTS`. The first time,
deploy those first: `push/deploy` (the push server's route) and `relay/deploy-ru` (the Caddy
route). Each publish is newer than the last (it is signed with the time), so phones take it.

To add a relay: run it (`relay/deploy`, or `relay/deploy-ru` on a server shared with other
sites, with its own `MAU_RELAY_DOMAIN`; it asks our push server who gets in, see above), give it a DNS name (in `~/home-vpn`, `dns/records` then
`dns/apply`), check it lets a client in (`mau relay set https://<it>/ --token -` on a test host,
then `mau relay reset`), add it to `relay/relays.json` in a pull request, then
`push/relays publish` once it is merged. Order is preference: the host listens on the first and falls
back down the list. Keep `https://relay.driftstatic.com/` first while apps or hosts from before
the list are about: they use only it (`push/relays` warns otherwise). To take one out, publish
the list without it: hosts on it move to the first of the list that lets them in, phones look
there no more once the host is elsewhere (and a phone that cannot find its host fetches the
list again); keep it running a few days, as a host on a Mac asleep or offline fetches the list
only when it is back.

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
