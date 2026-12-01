// Our relay's access token is baked in at build time: MAU_RELAY_TOKEN, else
// ~/.config/mau/relay-token. Without one the build still works, but cannot use our relay: such a
// build runs on a relay of its own (`mau relay set`, or the app's Relays) or `MAU_RELAY_URL`.
// Official builds set MAU_REQUIRE_RELAY_TOKEN=1 (scripts/testflight, scripts/release-host), so
// they fail rather than ship without it.
fn main() {
    println!("cargo:rerun-if-env-changed=MAU_RELAY_TOKEN");
    println!("cargo:rerun-if-env-changed=MAU_REQUIRE_RELAY_TOKEN");
    let usable = |t: String| Some(t.trim().to_string()).filter(|t| !t.is_empty());
    let token = std::env::var("MAU_RELAY_TOKEN").ok().and_then(usable).or_else(|| {
        let home = std::env::var("HOME").ok()?;
        let dir = std::path::Path::new(&home).join(".config/mau");
        let path = dir.join("relay-token");
        // Only paths that exist: cargo reruns the script every time for one that doesn't. The
        // folder's own time changes when the token file appears in it.
        for p in [&path, &dir] {
            if p.exists() {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
        std::fs::read_to_string(path).ok().and_then(usable)
    });
    let token = token.unwrap_or_else(|| {
        let required = std::env::var("MAU_REQUIRE_RELAY_TOKEN").is_ok_and(|v| v == "1");
        assert!(!required, "relay token: set MAU_RELAY_TOKEN or create ~/.config/mau/relay-token (MAU_REQUIRE_RELAY_TOKEN=1)");
        println!("cargo:warning=no relay token (MAU_RELAY_TOKEN or ~/.config/mau/relay-token): this build cannot use Mau's relay, only one of your own");
        String::new()
    });
    println!("cargo:rustc-env=MAU_RELAY_TOKEN={token}");
}
