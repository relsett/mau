//! On the Mac: whisper.cpp's Metal code asks `@available(macOS 15.0, *)` before it uses newer
//! Metal, and the host is built for macOS 11 on (.cargo/config.toml), so the check runs on the
//! Mac it runs on, through compiler-rt's `__isPlatformVersionAtLeast`. Rust links without the
//! C compiler's own runtime: it is named here.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = Command::new("xcrun").args(["clang", "--print-runtime-dir"]).output().expect("xcrun clang (Xcode's command line tools)");
    let dir = String::from_utf8(out.stdout).expect("a path").trim().to_string();
    assert!(std::path::Path::new(&dir).join("libclang_rt.osx.a").exists(), "no libclang_rt.osx.a in {dir}");
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=clang_rt.osx");
}
