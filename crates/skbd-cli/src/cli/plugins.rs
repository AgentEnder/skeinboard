//! Installing plugins and listing them.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::json;
use skbd_config::config;
use skbd_plugin_api::Manifest;

use super::{Flags, pad};

fn dir() -> PathBuf {
    config::dir().join("plugins")
}

/// What a plugin may reach, one line for each kind it asked for.
fn reach(manifest: &Manifest) -> Vec<String> {
    let p = &manifest.permissions;
    let kinds = [("runs", &p.exec), ("reads", &p.read), ("network", &p.hosts), ("environment", &p.env)];
    let lines: Vec<String> = kinds
        .iter()
        .filter(|(_, named)| !named.is_empty())
        .map(|(kind, named)| format!("{kind}: {}", named.join(", ")))
        .collect();
    if lines.is_empty() { vec!["reaches nothing on this machine".to_string()] } else { lines }
}

fn provides(manifest: &Manifest) -> String {
    let named: Vec<String> = manifest
        .capabilities
        .iter()
        .filter_map(|c| serde_json::to_value(c).ok()?.as_str().map(str::to_string))
        .collect();
    named.join(", ")
}

pub(super) fn plugins(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let (manifests, failed) = skbd_plugins::listed(&dir());
    if f.on("json") {
        println!("{}", serde_json::to_string_pretty(&json!({ "plugins": manifests, "failed": failed }))?);
        return Ok(());
    }
    for manifest in &manifests {
        println!("{} {} {}", pad(&manifest.name, 14), pad(&manifest.version, 8), provides(manifest));
        for line in reach(manifest) {
            println!("{} {line}", pad("", 14));
        }
    }
    for why in &failed {
        println!("BROKEN  {why}");
    }
    if manifests.is_empty() && failed.is_empty() {
        println!("no plugin is installed");
    }
    println!("\nplugins  {}", dir().display());
    Ok(())
}

pub(super) fn plugin(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    match (f.word(0), f.word(1)) {
        (Some("create"), Some(name)) => {
            let into = f.text("dir").map_or_else(|| PathBuf::from(name), PathBuf::from);
            skbd_plugins::scaffold(name, &into, f.text("sdk"))?;
            println!("{name} created -> {}", into.display());
            println!("it reports the issues in ~/.skeinboard/{name}/issues.json until you change src/lib.rs");
            println!("install it with: skbd plugin add {} --build", into.display());
            Ok(())
        }
        (Some("add"), Some(from)) => {
            if f.on("build") {
                skbd_plugins::build(Path::new(from))?;
            }
            let manifest = skbd_plugins::install(Path::new(from), &dir(), &config::home_dir(), f.on("force"))?;
            println!("{} {} installed -> {}", manifest.name, manifest.version, dir().join(&manifest.name).display());
            println!("provides: {}", provides(&manifest));
            for line in reach(&manifest) {
                println!("{line}");
            }
            Ok(())
        }
        (Some("remove"), Some(name)) => {
            skbd_plugins::remove(&dir(), name)?;
            println!("{name} removed");
            Ok(())
        }
        _ => bail!(
            "plugin needs: create <name> [--dir <path>] [--sdk <path|git url>] | add <dir> [--build] [--force] | remove <name>"
        ),
    }
}
