# Modified copy of iroh 1.4.1

This is the `iroh` 1.4.1 package from crates.io (<https://github.com/n0-computer/iroh>,
MIT OR Apache-2.0), used through `[patch.crates-io]` in the workspace `Cargo.toml`.
`LICENSE-MIT` and `LICENSE-APACHE` were added from the upstream repository (tag `v1.4.1`)
because the crates.io package does not include them. `LICENSE-BSD3` is upstream's notice for
code derived from Tailscale.

## Changed files

- `src/socket/remote_map/remote_state.rs`: `UPGRADE_INTERVAL` is 5 s instead of 60 s.

  Hole punching is driven by the client side only, and after a failed attempt iroh retries
  it only when an address changes or on this tick. With 60 s, a phone that moved from Wi-Fi to
  LTE could stay on the relay for a minute or more. Attempts are still rate-limited by
  `HOLEPUNCH_ATTEMPTS_INTERVAL` (5 s).

Nothing else differs from the published package (`diff -r` against
`~/.cargo/registry/src/*/iroh-1.4.1`). Drop this copy once upstream makes the interval
configurable or shorter.
