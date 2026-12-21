//! Compiles the plugins the board is built with to WebAssembly, so the
//! library can hold them. They are a workspace of their own, built into a
//! directory of their own, so this build and that one never wait on each other.

use std::path::{Path, PathBuf};
use std::process::Command;

const BUILT_IN: [&str; 5] = ["github", "linear", "claude", "codex", "git"];

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = here.join("../..");
    let plugins = repo.join("plugins");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for watched in ["plugins/sdk", "plugins/Cargo.toml", "plugins/Cargo.lock", "crates/skbd-plugin-api/src"] {
        println!("cargo:rerun-if-changed={}", repo.join(watched).display());
    }
    // Every profile of the board shares one build of the plugins.
    let target = repo.join("app/target/plugins");
    for name in BUILT_IN {
        println!("cargo:rerun-if-changed={}", plugins.join(name).display());
        build(&plugins, &target, name);
        let built = target.join(format!("wasm32-unknown-unknown/release/skbd_plugin_{name}.wasm"));
        std::fs::copy(&built, out.join(format!("{name}.wasm")))
            .unwrap_or_else(|err| panic!("{} was not built: {err}", built.display()));
    }
}

fn build(plugins: &Path, target: &Path, name: &str) {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut build = Command::new(cargo);
    build
        .args(["build", "--release", "--target", "wasm32-unknown-unknown", "-p", &format!("skbd-plugin-{name}")])
        .arg("--target-dir")
        .arg(target)
        .current_dir(plugins);
    // What the outer build set for the host does not hold for WebAssembly.
    for outer in
        ["CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR"]
    {
        build.env_remove(outer);
    }
    let ran = build.output().expect("cargo could not be started");
    assert!(
        ran.status.success(),
        "the {name} plugin did not build (`rustup target add wasm32-unknown-unknown` adds the target):\n{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}
