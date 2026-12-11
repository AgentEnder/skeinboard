//! Installing plugins and listing them.

use std::path::PathBuf;

use anyhow::{Result, bail};
use skbd_ops::plugins::{self, How, Reach};

use super::{Flags, pad};

/// What a plugin may reach, one line for each kind it asked for.
fn reach(reach: &[Reach]) -> Vec<String> {
    let lines: Vec<String> = reach.iter().map(|r| format!("{}: {}", r.kind, r.named.join(", "))).collect();
    if lines.is_empty() { vec!["reaches nothing on this machine".to_string()] } else { lines }
}

pub(super) fn plugins(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let all = plugins::listing();
    if f.on("json") {
        println!("{}", serde_json::to_string_pretty(&all)?);
        return Ok(());
    }
    for plugin in &all.plugins {
        let kind = if plugin.built_in { "built in" } else { "installed" };
        let off = if plugin.on { "" } else { "  (off)" };
        println!(
            "{} {} {} {}{off}",
            pad(&plugin.name, 14),
            pad(&plugin.version, 8),
            pad(kind, 10),
            plugin.provides.join(", ")
        );
        for line in reach(&plugin.reach) {
            println!("{} {line}", pad("", 14));
        }
        if let Some(source) = &plugin.source {
            let commit = source.commit.get(..7).map(|short| format!(" at {short}")).unwrap_or_default();
            println!("{} from {}{commit}", pad("", 14), source.from);
        }
    }
    for why in &all.failed {
        println!("BROKEN  {why}");
    }
    println!("\nplugins  {}", all.dir.display());
    Ok(())
}

/// Install what a folder or a git repository holds.
fn add(from: &str, f: &Flags) -> Result<()> {
    let offer = plugins::offer(from)?;
    let how = How { build: f.on("build"), replace: f.on("force"), only: f.text("only").map(str::to_string) };
    let installed = plugins::install(&offer, &how);
    plugins::discard(&offer);
    let installed = installed?;
    for manifest in &installed.done {
        let into = skbd_config::config::plugins_dir().join(&manifest.name);
        println!("{} {} installed -> {}", manifest.name, manifest.version, into.display());
        println!("provides: {}", plugins::provides(manifest).join(", "));
        for line in reach(&plugins::reach(manifest)) {
            println!("{line}");
        }
    }
    for (name, why) in &installed.skipped {
        println!("{name} left out: {why}");
    }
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
        (Some("add"), Some(from)) => add(from, &f),
        (Some("remove"), Some(name)) => {
            plugins::remove(name)?;
            println!("{name} removed");
            Ok(())
        }
        (Some(turn @ ("on" | "off")), Some(name)) => {
            plugins::turn(name, turn == "on")?;
            println!("{name} is {turn}");
            Ok(())
        }
        _ => bail!(
            "plugin needs: create <name> [--dir <path>] [--sdk <path|git url>] | add <dir|git url> [--build] [--force] [--only <name>] | remove <name> | on <name> | off <name>"
        ),
    }
}
