//! Loads Skeinboard plugins and gives each only what its manifest asks for.
//!
//! A plugin is a directory holding `plugin.json`, which is its
//! [`Manifest`], and `plugin.wasm`. The module runs in Extism with no access
//! to the machine of its own. It reaches the network only at the hosts its
//! manifest lists, and reaches programs, files and the environment only
//! through the host functions here, each of which checks the manifest first.
//!
//! Every call into a plugin and every host function takes JSON and answers
//! with JSON.

pub mod grant;

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use extism::{PTR, PluginBuilder, UserData, Wasm, host_fn};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use skbd_plugin_api::{Action, Actor, Capability, Done, Heard, Manifest, Provider, Ref, Scanned, Scope};

pub use grant::Grant;

/// The most a plugin is handed from one read of a file.
const MOST_READ: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct Exec {
    program: String,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
struct ReadFile {
    path: String,
    /// Where to start. A negative number counts back from the end.
    #[serde(default)]
    offset: i64,
    #[serde(default)]
    length: Option<u64>,
}

fn refused(why: String) -> String {
    json!({ "refused": why }).to_string()
}

fn exec(grant: &Grant, request: &str) -> String {
    let Ok(Exec { program, args }) = serde_json::from_str(request) else {
        return refused("exec takes {\"program\": \"name\", \"args\": [..]}".to_string());
    };
    let program = match grant.program(&program) {
        Ok(program) => program,
        Err(why) => return refused(why),
    };
    match Command::new(program).args(&args).stdin(Stdio::null()).output() {
        Ok(out) => json!({
            "ok": out.status.success(),
            "code": out.status.code(),
            "stdout": String::from_utf8_lossy(&out.stdout),
            "stderr": String::from_utf8_lossy(&out.stderr),
        })
        .to_string(),
        Err(err) => refused(format!("{program} could not be started: {err}")),
    }
}

fn read(grant: &Grant, request: &str) -> String {
    let Ok(ReadFile { path, offset, length }) = serde_json::from_str(request) else {
        return refused("read takes {\"path\": \"..\", \"offset\": 0, \"length\": 1024}".to_string());
    };
    let real = match grant.readable(&path) {
        Ok(real) => real,
        Err(why) => return refused(why),
    };
    let took = || -> std::io::Result<(Vec<u8>, u64)> {
        let mut file = std::fs::File::open(&real)?;
        let size = file.metadata()?.len();
        let from = if offset < 0 { size.saturating_sub(offset.unsigned_abs()) } else { (offset as u64).min(size) };
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.take(length.unwrap_or(MOST_READ).min(MOST_READ)).read_to_end(&mut bytes)?;
        Ok((bytes, size))
    };
    match took() {
        Ok((bytes, size)) => json!({ "text": String::from_utf8_lossy(&bytes), "size": size }).to_string(),
        Err(err) => refused(format!("{path}: {err}")),
    }
}

host_fn!(skbd_exec(grant: Grant; request: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(exec(&grant, &request))
});

host_fn!(skbd_read(grant: Grant; request: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(read(&grant, &request))
});

host_fn!(skbd_env(grant: Grant; name: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(grant.env(&name).unwrap_or_default())
});

/// A plugin that is loaded and ready to be asked.
pub struct Loaded {
    pub manifest: Manifest,
    pub dir: PathBuf,
    plugin: extism::Plugin,
}

/// Load the plugin in a directory. `home` is what a leading `~` in its
/// permissions stands for.
pub fn load(dir: &Path, home: &Path) -> Result<Loaded> {
    let manifest = manifest_in(dir)?;
    if let Some(why) = manifest.refused() {
        bail!("the plugin in {} cannot be loaded: {why}", grant::shown(dir));
    }

    let mut wasm = extism::Manifest::new([Wasm::file(dir.join("plugin.wasm"))]);
    // With no host listed the plugin reaches no network at all.
    wasm = match manifest.permissions.hosts.as_slice() {
        [] => wasm.disallow_all_hosts(),
        hosts => wasm.with_allowed_hosts(hosts.iter().cloned()),
    };
    let grant = UserData::new(Grant {
        plugin: manifest.name.clone(),
        permissions: manifest.permissions.clone(),
        home: home.to_path_buf(),
    });
    let plugin = PluginBuilder::new(wasm)
        .with_wasi(false)
        .with_function("skbd_exec", [PTR], [PTR], grant.clone(), skbd_exec)
        .with_function("skbd_read", [PTR], [PTR], grant.clone(), skbd_read)
        .with_function("skbd_env", [PTR], [PTR], grant, skbd_env)
        .build()
        .with_context(|| format!("loading {}", grant::shown(&dir.join("plugin.wasm"))))?;
    Ok(Loaded { manifest, dir: dir.to_path_buf(), plugin })
}

/// The manifest in a plugin's directory, whether or not the board can load it.
fn manifest_in(dir: &Path) -> Result<Manifest> {
    let named = dir.join("plugin.json");
    let text = std::fs::read_to_string(&named).with_context(|| format!("reading {}", grant::shown(&named)))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not a manifest", grant::shown(&named)))
}

/// The directories under `plugins` that hold a plugin, in name order.
fn dirs(plugins: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(plugins) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.join("plugin.json").is_file()).collect();
    dirs.sort();
    dirs
}

/// What each installed plugin says of itself, read without running any of them,
/// and why each of the others cannot be read.
pub fn listed(plugins: &Path) -> (Vec<Manifest>, Vec<String>) {
    let (mut manifests, mut failed) = (Vec::new(), Vec::new());
    for dir in dirs(plugins) {
        match manifest_in(&dir) {
            Ok(manifest) => match manifest.refused() {
                Some(why) => failed.push(format!("the plugin in {} cannot be loaded: {why}", grant::shown(&dir))),
                None => manifests.push(manifest),
            },
            Err(err) => failed.push(format!("{err:#}")),
        }
    }
    (manifests, failed)
}

/// Copy the plugin in `from` into `plugins`, under its own name, once it loads.
/// One already installed under that name stays unless `replace` is set.
pub fn install(from: &Path, plugins: &Path, home: &Path, replace: bool) -> Result<Manifest> {
    let manifest = load(from, home)?.manifest;
    let into = plugins.join(&manifest.name);
    if into.exists() && !replace {
        bail!("a plugin named {} is already installed; --force replaces it", manifest.name);
    }
    std::fs::create_dir_all(&into).with_context(|| format!("making {}", grant::shown(&into)))?;
    for file in ["plugin.json", "plugin.wasm"] {
        std::fs::copy(from.join(file), into.join(file)).with_context(|| format!("copying {file}"))?;
    }
    Ok(manifest)
}

/// Take an installed plugin out.
pub fn remove(plugins: &Path, name: &str) -> Result<()> {
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let dir = plugins.join(name);
    if !plain || !dir.join("plugin.json").is_file() {
        bail!("no plugin named {name} is installed");
    }
    std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", grant::shown(&dir)))
}

/// Every plugin under a directory, by name, and why each of the others would not load.
pub fn load_all(plugins: &Path, home: &Path) -> (Vec<Loaded>, Vec<String>) {
    let (mut loaded, mut failed) = (Vec::new(), Vec::new());
    for dir in dirs(plugins) {
        match load(&dir, home) {
            Ok(plugin) => loaded.push(plugin),
            Err(err) => failed.push(format!("{err:#}")),
        }
    }
    (loaded, failed)
}

impl Loaded {
    /// Call one of the plugin's functions with a request and read its answer.
    fn ask<Q: Serialize, A: DeserializeOwned>(&mut self, needs: Capability, function: &str, request: &Q) -> Result<A> {
        let name = &self.manifest.name;
        if !self.manifest.can(needs) {
            bail!("the {name} plugin does not declare the capability {function} needs");
        }
        if !self.plugin.function_exists(function) {
            bail!("the {name} plugin declares a capability and has no `{function}` function for it");
        }
        let request = serde_json::to_string(request)?;
        let answer: String =
            self.plugin.call(function, request.as_str()).with_context(|| format!("{name}: {function}"))?;
        serde_json::from_str(&answer)
            .with_context(|| format!("{name}: {function} answered with something that is not its answer"))
    }

    /// The capability a fetch needs: whichever of the two the plugin has.
    fn source(&self) -> Capability {
        if self.manifest.can(Capability::Changes) { Capability::Changes } else { Capability::Issues }
    }
}

impl Provider for Loaded {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn sweep(&mut self, scope: &Scope) -> Result<Scanned> {
        self.ask(self.source(), "sweep", scope)
    }

    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        self.ask(self.source(), "fetch", &json!({ "refs": refs }))
    }

    /// A plugin with nothing more to read leaves the function out.
    fn detail(&mut self, items: &mut [Ref]) -> Result<()> {
        if !self.plugin.function_exists("detail") {
            return Ok(());
        }
        let detailed: Vec<Ref> = self.ask(self.source(), "detail", &json!({ "items": items }))?;
        for item in detailed {
            if let Some(had) = items.iter_mut().find(|had| had.r#ref.eq_ignore_ascii_case(&item.r#ref)) {
                *had = item;
            }
        }
        Ok(())
    }

    fn heard(&mut self, items: &[Ref]) -> Result<Heard> {
        if !self.plugin.function_exists("heard") {
            return Ok(Heard::default());
        }
        self.ask(self.source(), "heard", &json!({ "items": items }))
    }
}

impl Actor for Loaded {
    fn act(&mut self, action: &Action) -> Result<Done> {
        self.ask(action.needs(), "act", action)
    }
}
