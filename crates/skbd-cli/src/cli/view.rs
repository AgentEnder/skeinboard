//! The commands that read the store and the settings, and `config` and
//! `theme`, which change only the settings and the theme packs.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;
use skbd_ops::Ops;
use skbd_ops::view::{self, List};

use super::{Flags, LANE_ORDER, heading, line, pad};

pub(super) fn pretty(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(super) fn list(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let rows = view::list(ops, &List { all: f.on("all"), lane: f.on("lane").then(|| f.shown("lane")) })?;
    if f.on("json") {
        return pretty(&rows);
    }
    if rows.is_empty() {
        println!("no tasks");
    }
    for r in &rows {
        println!("{}", line(r));
    }
    Ok(())
}

pub(super) fn board(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    // The whole view model, as the app renders it.
    if f.on("json") && f.on("full") {
        println!("{}", serde_json::to_string(&view::board_view(ops, !f.on("no-spawn")))?);
        return Ok(());
    }

    if f.on("review") {
        return review_board(ops, f.on("json"));
    }

    let lanes = view::lanes(ops, f.on("all"));
    if f.on("json") {
        return pretty(&lanes);
    }

    let mut printed = 0;
    for lane in LANE_ORDER {
        let items = lanes.of(lane);
        if items.is_empty() {
            continue;
        }
        println!("\n{} ({})", heading(lane), items.len());
        for r in items {
            println!("{}", line(r));
        }
        printed += items.len();
    }
    if printed == 0 {
        println!("no tasks");
    }
    Ok(())
}

fn review_board(ops: &Ops, json: bool) -> Result<()> {
    let columns = view::review_board(ops);
    if json {
        return pretty(&columns);
    }
    let headed = [("queued", "QUEUED FOR REVIEW"), ("agent", "IN AGENT REVIEW"), ("human", "READY FOR HUMAN REVIEW")];
    let mut printed = 0;
    for (column, heading) in headed {
        let items = columns.of(column);
        if items.is_empty() {
            continue;
        }
        println!("\n{heading} ({})", items.len());
        for r in items {
            println!("{}", line(r));
            println!("  = {}", r.reading.as_ref().map(|reading| reading.why.as_str()).unwrap_or_default());
        }
        printed += items.len();
    }
    if printed == 0 {
        println!("nothing to review");
    }
    Ok(())
}

pub(super) fn needs_rebase(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let out = view::needs_rebase(ops, f.on("all"));
    if f.on("json") {
        return pretty(&out);
    }
    if out.is_empty() {
        println!("nothing needs a rebase");
        return Ok(());
    }
    for r in &out {
        println!("{}  {}  ({})", r.pr, r.why, r.task);
    }
    println!("\nTo hand them to an agent:");
    println!("  {}", view::rebase_request(&out.iter().map(|r| r.pr.as_str()).collect::<Vec<_>>()));
    Ok(())
}

pub(super) fn show(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let shown = view::show(ops, f.word(0))?;
    if f.on("json") {
        return pretty(&shown);
    }
    println!("{}", line(&shown.summary));
    for link in &shown.summary.links {
        println!("  link {link}");
    }
    println!("  file {}", shown.summary.file.display());
    if !shown.body.trim().is_empty() {
        println!("\n{}", shown.body.trim());
    }
    Ok(())
}

pub(super) fn requests(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let rows = view::requests(ops);
    if f.on("json") {
        return pretty(&rows);
    }
    if rows.is_empty() {
        println!("no requests");
    }
    for r in &rows {
        let action = r.request.as_ref().map(|q| q.action.as_str()).unwrap_or_default();
        println!("{} {}  {}", pad(action, 8), r.id, r.title);
    }
    Ok(())
}

pub(super) fn feedback(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    if f.on("dismiss") {
        let aside = view::dismiss_feedback(ops, f.word(0))?;
        println!("{}: set aside {} comment(s)", aside.id, aside.count);
        return Ok(());
    }
    let waiting = view::feedback(ops, f.word(0))?;
    if f.on("json") {
        return pretty(&waiting.items);
    }
    if waiting.items.is_empty() {
        println!("{} has no feedback waiting", waiting.id);
    }
    for w in &waiting.items {
        let said = |field: Option<&Value>| match field {
            None => "undefined".to_string(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        };
        let or_undefined = |field: &Option<String>| field.clone().unwrap_or_else(|| "undefined".to_string());
        let url = w.extra.get("url").and_then(Value::as_str).unwrap_or_default();
        println!(
            "{} on {}, {} ({})\n{url}\n\n{}\n",
            w.author.clone().unwrap_or_else(|| "null".to_string()),
            or_undefined(&w.r#ref),
            w.at.clone().unwrap_or_else(|| "null".to_string()),
            said(w.extra.get("kind")),
            said(w.extra.get("body")).trim(),
        );
    }
    Ok(())
}

pub(super) fn themes(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let packs = view::themes();
    if f.on("json") {
        return pretty(&packs);
    }
    for p in &packs {
        let state = match p.problems.first() {
            Some(problem) => format!("BROKEN  {problem}"),
            None => p.manifest.as_ref().and_then(|m| m["name"].as_str()).unwrap_or("undefined").to_string(),
        };
        println!("{} {} {state}", pad(&p.id, 12), pad(p.source.unwrap_or_default(), 8));
    }
    println!(
        "\nbuilt in {}\nyours    {}",
        skbd_board::themes::builtin_dir().display(),
        skbd_board::themes::user_dir().display()
    );
    Ok(())
}

pub(super) fn theme(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let (Some("install"), Some(from)) = (f.word(0), f.word(1)) else { bail!("theme needs: install <dir>") };
    let pack = view::install_theme(Path::new(from))?;
    println!("{} installed -> {}", pack.id, pack.dir.display());
    Ok(())
}

/// Show the settings and where each comes from, or change one.
pub(super) fn config(argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let key = f.word(1);
    match f.word(0) {
        Some("set") => {
            let (Some(key), true) = (key, f.words.len() > 2) else { bail!("config set needs a key and a value") };
            let set = view::set_setting(key, &f.words[2..].join(" "))?;
            println!("{} = {}", set.key, serde_json::to_string(&set.value)?);
            return Ok(());
        }
        Some("unset") => {
            let Some(key) = key else { bail!("config unset needs a key") };
            view::unset_setting(key)?;
            println!("{key} unset");
            return Ok(());
        }
        Some("checkout") => {
            let (Some(slug), Some(dir)) = (key, f.word(2)) else {
                bail!("config checkout needs <owner>/<repo> and a directory")
            };
            let named = view::set_checkout(slug, dir)?;
            println!("{} is checked out at {}", named.slug, named.dir.display());
            return Ok(());
        }
        Some("base") => {
            let (Some(slug), base) = (key, f.word(2)) else { bail!("config base needs <owner>/<repo> and a ref") };
            if base.is_some() == f.on("unset") {
                bail!("config base needs a ref or --unset, and not both");
            }
            let pinned = view::set_base(slug, base)?;
            match pinned.base {
                Some(base) => println!("{} is cut from {base}", pinned.slug),
                None => println!("{} is cut from what its remote has", pinned.slug),
            }
            return Ok(());
        }
        Some("checkouts") => {
            let rows = view::checkouts(&[])?;
            if f.on("json") {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            for row in &rows {
                let place = match (&row.path, row.from) {
                    (Some(path), "checkouts") if row.missing => format!("{} (no checkout there)", path.display()),
                    (Some(path), "checkouts") => path.display().to_string(),
                    (Some(path), _) => format!("{} (under reposDir)", path.display()),
                    (None, _) => "not chosen".to_string(),
                };
                let base = row.base_ref.as_ref().map(|base| format!("  cut from {base}")).unwrap_or_default();
                println!("{:<32} {place}{base}", row.slug);
                for other in &row.found {
                    println!("{:<32} also at {}", "", other.display());
                }
            }
            return Ok(());
        }
        Some(verb) => bail!("config takes set, unset, checkout, checkouts or base, not {verb}"),
        None => {}
    }

    let all = view::settings()?;
    if f.on("json") {
        return pretty(&all);
    }
    println!("{}\n", all.file.display());
    for row in &all.settings {
        let value = match &row.value {
            Some(value) if row.from != "unset" => serde_json::to_string(value)?,
            _ => "(unset)".to_string(),
        };
        let from = match row.from {
            "env" => format!("  [{}]", row.env.as_deref().unwrap_or_default()),
            "fallback" => "  [fallback]".to_string(),
            _ => String::new(),
        };
        println!("  {} {value}{from}", pad(&row.key, 20));
        println!("  {} {}", pad("", 20), row.about);
    }
    Ok(())
}

/// Print each task whose status or lane changed between two snapshots.
fn print_moved(ops: &Ops, prev: &HashMap<String, String>, next: &[(String, String)]) {
    for (id, state) in next {
        if prev.get(id) != Some(state)
            && let Some(rec) = ops.store.read(id)
        {
            println!("{}", line(&ops.summary(&rec)));
        }
    }
}

fn pause(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds.clamp(0.001, 86_400.0)));
}

pub(super) fn watch(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let interval = f.number("interval", 20.0);
    let mut prev: HashMap<String, String> =
        if f.on("replay") { HashMap::new() } else { view::snapshot(ops).into_iter().collect() };
    if f.on("replay") {
        for r in view::list(ops, &List { all: true, lane: None })? {
            println!("{}", line(&r));
        }
    }
    loop {
        let next = view::snapshot(ops);
        print_moved(ops, &prev, &next);
        let now: HashMap<String, String> = next.into_iter().collect();
        let mut gone: Vec<&String> = prev.keys().filter(|id| !now.contains_key(*id)).collect();
        gone.sort();
        for id in gone {
            println!("{id} removed");
        }
        prev = now;
        if f.on("once") {
            return Ok(());
        }
        pause(interval);
    }
}

/// Like watch, but it ends once nothing is in flight.
pub(super) fn monitor(ops: &Ops, argv: &[String]) -> Result<()> {
    let f = Flags::parse(argv);
    let interval = f.number("interval", 30.0);
    let mut prev: HashMap<String, String> = view::snapshot(ops).into_iter().collect();
    loop {
        let next = view::snapshot(ops);
        print_moved(ops, &prev, &next);
        prev = next.into_iter().collect();
        if !view::busy(ops) {
            println!("=== nothing is in flight");
            return Ok(());
        }
        pause(interval);
    }
}
