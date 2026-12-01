# Security

Mau reaches into the computers where your agents run, so a hole in it can matter a lot. If you
find one, please tell us privately first.

## Reporting a vulnerability

Use GitHub's private reporting: <https://github.com/relsett/mau/security/advisories/new>.
Please don't open a public issue, pull request or discussion about it until it is fixed.

Say what is affected (the app, the watch app, `mau-host`, `mau-core`, the relay or the push
server), the version or commit, how to reproduce it, and what an attacker gains. A proof of
concept helps, but keep it to your own devices and accounts.

We answer within a week, keep you posted while we fix it, and credit you in the advisory
unless you'd rather not be named.

## What is in scope

- The iPhone and Apple Watch apps, `mau-host` and `mau-core` in this repository, at the latest
  release or on `main`.
- Our relay and push server (`relay.driftstatic.com`): for these, report what you find without
  testing against them beyond your own devices. No load tests or denial of service, and don't
  read or change anyone else's data.

Of special interest: anything that lets someone other than a paired phone read a host's
sessions or type into them, read notifications or traffic in the clear, or break out of the
folders and files the host is meant to serve.

## Supported versions

Fixes go into the next release of the app and of `mau-host`. Older versions are not patched:
update to the latest.
