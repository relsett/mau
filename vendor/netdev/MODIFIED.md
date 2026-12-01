# Modified copy of netdev 0.46.3

This is the `netdev` 0.46.3 package from crates.io (<https://github.com/shellrow/netdev>, MIT,
see `LICENSE`), used through `[patch.crates-io]` in the workspace `Cargo.toml`. It reaches the
build through iroh → netwatch 0.19, and 0.46.3 does not compile for iOS: the iOS SDK has no
`SIOCGIFAFLAG_IN6`. The change is a backport of the fix in netdev 0.47.

## Changed files

- `src/os/darwin/mod.rs`: the `ipv6_addr_flags` module is built only on macOS
  (`#[cfg(target_os = "macos")]`).
- `src/interface/ipv6_addr_flags.rs`: the Darwin implementation is used only on macOS; iOS
  takes the same fallback as Linux and Android (default flags).

Nothing else differs from the published package. Drop this copy once iroh moves to
netwatch 0.20 or later (netdev 0.47+).
