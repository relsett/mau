#!/bin/sh
# Installs the Mau host on this Mac or Linux computer:
#   curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh
# Puts mau-host in ~/.local/bin, starts it at login (launchd on the Mac, a systemd user unit on
# Linux), links `mau`, shows the pairing QR. MAU_LANG=ru before `sh` makes its alerts Russian.
set -e

# The key scripts/release-host signs the Linux archives with (its private half stays with
# whoever releases), as an ssh-keygen allowed_signers line.
SIGNER='mau-host ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA4XGKVsef6i3an8b1go2jcm95ehoq3JEgEFg0qoa6oC'

# Where the archives come from: the GitHub releases of this repository. scripts/release-host
# writes its tag into the copy it publishes, so that copy fetches the archives of its own
# release, never those of a newer or older one; this file as it is in git (no tag) takes the
# latest release.
REPO='relsett/mau'
TAG=''

# Downloads $1 and checks it against its .sha256 next to it. HTTPS only, TLS 1.2 or newer,
# redirects included (GitHub sends release downloads on to its file servers). The checksum
# comes from the same place, so it only catches a damaged download: with "signed" the archive
# must also carry our signature ($1.sig, checked by `verify`); on the Mac the binary's
# Developer ID is checked after.
fetch() {
  curl --proto '=https' --tlsv1.2 -fsSL "$BASE/$1" -o "$TMP/$1"
  curl --proto '=https' --tlsv1.2 -fsSL "$BASE/$1.sha256" -o "$TMP/sum"
  if command -v sha256sum >/dev/null 2>&1; then check="sha256sum -c"; else check="shasum -a 256 -c"; fi
  (cd "$TMP" && $check sum >/dev/null) || { echo "The download is damaged, try again."; exit 1; }
  if [ "$2" = signed ]; then
    curl --proto '=https' --tlsv1.2 -fsSL "$BASE/$1.sig" -o "$TMP/$1.sig" \
      || { echo "The download has no signature: not installing it."; exit 1; }
    if ! verify "$TMP/$1"; then
      if grep -qi "illegal option\|unknown option" "$TMP/verify.log"; then
        echo "Checking the download needs OpenSSH 8.1 or newer (ssh-keygen -Y): update it, then run this again."
      else
        echo "The download is not signed by Mau: not installing it."
      fi
      exit 1
    fi
  fi
  tar -xzf "$TMP/$1" -C "$TMP"
}

# Checks the signature $1.sig of the file $1 against SIGNER (OpenSSH 8.1 or newer).
verify() {
  printf '%s\n' "$SIGNER" > "$TMP/allowed_signers"
  ssh-keygen -Y verify -f "$TMP/allowed_signers" -I mau-host -n mau-host -s "$1.sig" < "$1" > "$TMP/verify.log" 2>&1
}

# Where the program $1 is: on PATH, or in Homebrew's folder (/opt/homebrew on Apple silicon,
# /usr/local on Intel), which a fresh shell may lack. Nothing when it is in neither.
homebrew() {
  command -v "$1" 2>/dev/null && return
  for dir in /opt/homebrew/bin /usr/local/bin; do
    if [ -x "$dir/$1" ]; then echo "$dir/$1"; return; fi
  done
  return 0
}

main() {
  # MAU_RELEASES: another place laid out like GitHub's releases (HTTPS only, as fetch takes no
  # other), for tests: <it>/download/<tag>/<file>, <it>/latest/download/<file>.
  RELEASES=${MAU_RELEASES:-https://github.com/$REPO/releases}
  if [ -n "$TAG" ]; then BASE="$RELEASES/download/$TAG"; else BASE="$RELEASES/latest/download"; fi
  BIN="$HOME/.local/bin"

  TMP=$(mktemp -d)
  trap 'rm -rf "$TMP"' EXIT

  case "$(uname -s)" in
  Darwin)
    # One universal binary, for Apple silicon and Intel; built for macOS 11 and newer.
    [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 11 ] || { echo "Mau needs macOS 11 or newer."; exit 1; }
    # Agents run in tmux or Herdr; with neither, tmux comes from Homebrew.
    if [ -z "$(homebrew tmux)" ] && [ -z "$(homebrew herdr)" ] && [ ! -x "$BIN/herdr" ]; then
      brew=$(homebrew brew)
      if [ -n "$brew" ]; then
        echo "Installing tmux…"
        "$brew" install tmux
      else
        echo "Mau sees agents in tmux or Herdr. Install one (tmux through Homebrew: https://brew.sh), then run this again."
        exit 1
      fi
    fi
    fetch mau-host.tar.gz
    codesign --verify --strict -R='anchor apple generic and certificate leaf[subject.OU] = "GX2UMT3PY7"' "$TMP/mau-host" \
      || { echo "The download is not signed by Mau."; exit 1; }
    ;;
  Linux)
    case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) echo "Mau runs on x86_64 and arm64 Linux, not $(uname -m)."; exit 1 ;;
    esac
    # It runs as a systemd user service, like any other at login.
    command -v systemctl >/dev/null 2>&1 || { echo "Mau needs systemd on Linux."; exit 1; }
    if ! command -v tmux >/dev/null 2>&1 && ! command -v herdr >/dev/null 2>&1 && [ ! -x "$BIN/herdr" ]; then
      echo "Mau sees agents in tmux or Herdr. Install one, for example: sudo apt install tmux"
      exit 1
    fi
    # The archive's signature is checked with ssh-keygen.
    if ! command -v ssh-keygen >/dev/null 2>&1; then
      echo "Mau needs ssh-keygen (OpenSSH 8.1 or newer) to check the download. Install it, for example: sudo apt install openssh-client"
      exit 1
    fi
    fetch "mau-host-linux-$arch.tar.gz" signed
    # Without lingering, systemd stops user services at logout: a server keeps Mau running.
    # Allowed for your own user on most systems; mau-host says what to run if not.
    if [ -n "$USER" ]; then loginctl enable-linger "$USER" >/dev/null 2>&1 || true; fi
    ;;
  *)
    echo "Mau runs on macOS and Linux."
    exit 1
    ;;
  esac

  mkdir -p "$BIN"
  # A new file, then a rename: overwriting the running binary in place gets it killed.
  cp "$TMP/mau-host" "$BIN/mau-host.new"
  chmod 755 "$BIN/mau-host.new"
  mv -f "$BIN/mau-host.new" "$BIN/mau-host"
  exec "$BIN/mau-host" install
}

# Last, so that a download cut short (`curl | sh`) runs nothing.
main "$@"
