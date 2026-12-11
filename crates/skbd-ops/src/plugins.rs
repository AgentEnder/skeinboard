//! The plugins the board has: what each is and may reach, turning one on or
//! off, and installing more from a folder or a git repository.

use std::path::PathBuf;

use serde::Serialize;
use skbd_config::config;
use skbd_plugin_api::Manifest;
use skbd_plugins::{Candidate, Source};

use crate::Result;

/// One kind of thing a plugin may reach, and each thing of that kind.
#[derive(Clone, Debug, Serialize)]
pub struct Reach {
    pub kind: &'static str,
    pub named: Vec<String>,
}

/// What a plugin may reach on this machine, one entry for each kind it asked for.
pub fn reach(manifest: &Manifest) -> Vec<Reach> {
    let p = &manifest.permissions;
    let kinds =
        [("runs", &p.exec), ("reads", &p.read), ("writes", &p.write), ("network", &p.hosts), ("environment", &p.env)];
    let asked = kinds.into_iter().filter(|(_, named)| !named.is_empty());
    asked.map(|(kind, named)| Reach { kind, named: named.clone() }).collect()
}

/// What a plugin adds to the board, by capability name.
pub fn provides(manifest: &Manifest) -> Vec<String> {
    let name = |c| serde_json::to_value(c).ok()?.as_str().map(str::to_string);
    manifest.capabilities.iter().filter_map(name).collect()
}

/// One plugin the board has.
#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub name: String,
    pub version: String,
    /// Whether the board is built with it. One that is cannot be removed.
    pub built_in: bool,
    pub on: bool,
    pub provides: Vec<String>,
    pub reach: Vec<Reach>,
    /// Where it was installed from, when that was noted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// Every plugin, with where the installed ones are kept.
#[derive(Clone, Debug, Serialize)]
pub struct Listing {
    pub dir: PathBuf,
    pub plugins: Vec<Row>,
    /// Why each plugin that cannot be read cannot be.
    pub failed: Vec<String>,
}

/// Every plugin the board has, built-in ones first.
pub fn listing() -> Listing {
    let dir = config::plugins_dir();
    let off = config::plugins_off();
    let (installed, failed) = skbd_plugins::listed(&dir);
    let row = |manifest: &Manifest, built_in: bool| Row {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        built_in,
        on: !off.contains(&manifest.name),
        provides: provides(manifest),
        reach: reach(manifest),
        source: skbd_plugins::source_of(&dir, &manifest.name).filter(|_| !built_in),
    };
    let built_in = skbd_plugins::built_in_manifests();
    let plugins = built_in.iter().map(|m| row(m, true)).chain(installed.iter().map(|m| row(m, false))).collect();
    Listing { dir, plugins, failed }
}

/// Turn a plugin on or off. One that is off is not loaded: a sweep skips it
/// and its agent is not offered.
pub fn turn(name: &str, on: bool) -> Result<()> {
    if !skbd_plugins::manifests(&config::plugins_dir()).iter().any(|manifest| manifest.name == name) {
        bail!("no plugin named {name}");
    }
    Ok(config::turn_plugin(name, on)?)
}

/// Take an installed plugin out. Its settings stay in the file.
pub fn remove(name: &str) -> Result<()> {
    if skbd_plugins::is_built_in(name) {
        bail!("the board is built with {name}, so it can be turned off and not removed");
    }
    skbd_plugins::remove(&config::plugins_dir(), name)?;
    Ok(config::turn_plugin(name, true)?)
}

/// One plugin a folder or a repository holds.
#[derive(Clone, Debug, Serialize)]
pub struct Offered {
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub provides: Vec<String>,
    pub reach: Vec<Reach>,
    /// Whether it is compiled already. One that is not has to be built here.
    pub built: bool,
    /// Whether it holds source the board can build.
    pub source: bool,
    /// Whether one of its name is installed, which this one would replace.
    pub installed: bool,
    /// Why the board will not take it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// What a folder or a git repository offers to install.
#[derive(Clone, Debug, Serialize)]
pub struct Offer {
    /// The folder or the address that was asked about.
    pub from: String,
    /// Where its files are on this machine.
    pub root: PathBuf,
    /// The commit, when it is a repository. The board fetched `root` then,
    /// and `discard` deletes it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
    pub plugins: Vec<Offered>,
}

impl Offer {
    /// Whether installing any of these plugins compiles source on this machine.
    pub fn needs_build(&self) -> bool {
        self.plugins.iter().any(|plugin| plugin.problem.is_none() && !plugin.built)
    }
}

fn offered(found: Candidate) -> Offered {
    let installed = config::plugins_dir().join(&found.manifest.name).join("plugin.json").is_file();
    let unbuildable =
        (!found.built && !found.source).then(|| "it holds neither plugin.wasm nor source to build".into());
    Offered {
        name: found.manifest.name.clone(),
        version: found.manifest.version.clone(),
        provides: provides(&found.manifest),
        reach: reach(&found.manifest),
        built: found.built,
        source: found.source,
        installed,
        problem: found.problem.or(unbuildable),
        dir: found.dir,
    }
}

/// Look at what a folder or a git repository holds, without installing or
/// running any of it. A repository is fetched into a directory of its own.
pub fn offer(from: &str) -> Result<Offer> {
    let (root, commit) = if skbd_plugins::is_remote(from) {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_nanos());
        let root = std::env::temp_dir().join(format!("skbd-plugin-{}-{stamp}", std::process::id()));
        let commit = skbd_plugins::fetch(from, &root).inspect_err(|_| drop(std::fs::remove_dir_all(&root)))?;
        (root, commit)
    } else {
        let root = PathBuf::from(config::expand_home(from));
        if !root.is_dir() {
            bail!("{from} is neither a folder nor the address of a git repository");
        }
        (root, String::new())
    };
    let offer = Offer {
        from: from.to_string(),
        plugins: skbd_plugins::candidates(&root).into_iter().map(offered).collect(),
        root,
        commit,
    };
    if offer.plugins.is_empty() {
        discard(&offer);
        bail!("{from} holds no plugin: no folder in it has a plugin.json");
    }
    Ok(offer)
}

/// Delete what `offer` fetched. A folder of the person's own is left alone.
pub fn discard(offer: &Offer) {
    if !offer.commit.is_empty() {
        let _ = std::fs::remove_dir_all(&offer.root);
    }
}

/// How to install what was offered.
#[derive(Clone, Debug, Default)]
pub struct How {
    /// Compile a plugin that is not built, which runs its build scripts on this machine.
    pub build: bool,
    /// Replace a plugin of the same name.
    pub replace: bool,
    /// Install this one plugin and no other.
    pub only: Option<String>,
}

/// What an install did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Installed {
    pub done: Vec<Manifest>,
    /// Each plugin left out, and why.
    pub skipped: Vec<(String, String)>,
}

/// Install the plugins that were offered. One the board will not take is
/// left out and named. Nothing is installed when one of the rest cannot be.
pub fn install(offer: &Offer, how: &How) -> Result<Installed> {
    let wanted: Vec<&Offered> =
        offer.plugins.iter().filter(|plugin| how.only.as_ref().is_none_or(|only| *only == plugin.name)).collect();
    if wanted.is_empty() {
        let named = offer.plugins.iter().map(|plugin| plugin.name.as_str()).collect::<Vec<_>>().join(", ");
        bail!("{} holds no plugin of that name. It holds {named}", offer.from);
    }
    let mut out = Installed::default();
    let (skipped, taken): (Vec<&Offered>, Vec<&Offered>) =
        wanted.into_iter().partition(|plugin| plugin.problem.is_some());
    out.skipped =
        skipped.iter().map(|plugin| (plugin.name.clone(), plugin.problem.clone().unwrap_or_default())).collect();
    if taken.is_empty() {
        let (name, why) = &out.skipped[0];
        bail!("{name} cannot be installed: {why}");
    }
    for plugin in &taken {
        if !plugin.built && !how.build {
            bail!(
                "{} is not compiled: it holds no plugin.wasm. --build compiles it, which runs the build scripts in {} on this machine",
                plugin.name,
                offer.from
            );
        }
        if plugin.installed && !how.replace {
            bail!("a plugin named {} is already installed; --force replaces it", plugin.name);
        }
    }
    let (plugins, home) = (config::plugins_dir(), config::home_dir());
    for plugin in taken {
        if !plugin.built {
            skbd_plugins::build(&plugin.dir)?;
        }
        let manifest = skbd_plugins::install(&plugin.dir, &plugins, &home, how.replace)?;
        let from = if offer.commit.is_empty() { plugin.dir.to_string_lossy().into_owned() } else { offer.from.clone() };
        skbd_plugins::note_source(&plugins, &manifest.name, &Source { from, commit: offer.commit.clone() })?;
        out.done.push(manifest);
    }
    Ok(out)
}
