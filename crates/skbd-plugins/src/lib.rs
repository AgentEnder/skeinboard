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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use extism::{PTR, PluginBuilder, UserData, Wasm, host_fn};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use skbd_plugin_api::agent::{About, Activity, Adapter, ArgOpts, Asked, Asking, Opening, Said, Transcript};
use skbd_plugin_api::hook::{Event, Happened, Hooked};
use skbd_plugin_api::sessions::{self, Reading};
use skbd_plugin_api::{
    Action, Actor, Capability, Done, Failure, Heard, Manifest, Plan, Provider, Ref, Scanned, Scope, Spent,
};

pub use grant::Grant;

/// The most a plugin is handed from one read of a file.
const MOST_READ: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct Exec {
    program: String,
    #[serde(default)]
    args: Vec<String>,
    /// Run in an empty directory, and end it after this many milliseconds.
    #[serde(default)]
    within: Option<u64>,
    /// Run every program of that name on `PATH`, and say what each printed.
    #[serde(default)]
    each: bool,
}

#[derive(Deserialize)]
struct ListDir {
    dir: String,
    #[serde(default)]
    depth: usize,
}

fn refused(why: String) -> String {
    json!({ "refused": why }).to_string()
}

/// A program to run. Windows opens a console window for each one the board
/// starts, because the board has no console to share, so there it is told not to.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{Console::GetConsoleCP, Threading::CREATE_NO_WINDOW};
        // SAFETY: takes nothing, and answers zero to a process with no console.
        if unsafe { GetConsoleCP() } == 0 {
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
    }
    command
}

fn exec(grant: &Grant, request: &str) -> String {
    let Ok(Exec { program: named, args, within, each }) = serde_json::from_str(request) else {
        return refused("exec takes {\"program\": \"name\", \"args\": [..]}".to_string());
    };
    let program = match grant.program(&named) {
        Ok(program) => program,
        Err(why) => return refused(why),
    };
    if each {
        return json!({ "ok": true, "each": each_on_path(&named, &args) }).to_string();
    }
    let mut command = command(program);
    command.args(&args).stdin(Stdio::null());
    for name in &grant.withheld {
        command.env_remove(name);
    }
    if let Some(milliseconds) = within {
        command.current_dir(std::env::temp_dir());
        return match bounded(command, Duration::from_millis(milliseconds).min(MOST_RUN)) {
            Some(stdout) => json!({ "ok": true, "code": 0, "stdout": stdout, "stderr": "" }).to_string(),
            None => refused(format!("{program} did not finish in time")),
        };
    }
    match command.output() {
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

/// What each program of a name on `PATH` printed, in the order a shell finds them.
fn each_on_path(name: &str, args: &[String]) -> Vec<serde_json::Value> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut found: Vec<PathBuf> = Vec::new();
    let mut ran = Vec::new();
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let path = dir.join(&file);
        // A directory listed twice, or one that links to another, holds the same program.
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !path.is_file() || found.contains(&real) {
            continue;
        }
        let Ok(out) = command(&path).args(args).stdin(Stdio::null()).output() else { continue };
        found.push(real);
        let stdout = String::from_utf8_lossy(&out.stdout);
        ran.push(json!({ "path": grant::shown(&path), "ok": out.status.success(), "stdout": stdout }));
    }
    ran
}

/// The longest a program with a limit may run.
const MOST_RUN: Duration = Duration::from_secs(120);

/// What a program printed, when it ended well within the limit.
fn bounded(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let printed = std::thread::spawn(move || {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut pipe, &mut text).map(|_| text).ok()
    });
    let began = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return printed.join().ok().flatten().filter(|_| status.success()),
            Ok(None) if began.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn read(grant: &Grant, request: &str) -> String {
    let Ok(reading) = serde_json::from_str::<Reading>(request) else {
        return refused("read takes {\"path\": \"..\", \"offset\": 0, \"length\": 1024}".to_string());
    };
    let real = match grant.readable(&reading.path) {
        Ok(real) => real,
        Err(why) => return refused(why),
    };
    match sessions::read_at(&real, &reading, MOST_READ) {
        Ok(part) => json!(part).to_string(),
        Err(err) => refused(format!("{}: {err}", reading.path)),
    }
}

#[derive(Deserialize)]
struct WriteFile {
    path: String,
    text: String,
}

fn write(grant: &Grant, request: &str) -> String {
    let Ok(WriteFile { path, text }) = serde_json::from_str(request) else {
        return refused("write takes {\"path\": \"..\", \"text\": \"..\"}".to_string());
    };
    let file = match grant.writable(&path) {
        Ok(file) => file,
        Err(why) => return refused(why),
    };
    let made = file.parent().map_or(Ok(()), std::fs::create_dir_all);
    match made.and_then(|()| std::fs::write(&file, text)) {
        Ok(()) => json!({ "file": grant::shown(&file) }).to_string(),
        Err(err) => refused(format!("{path}: {err}")),
    }
}

/// The most levels down one listing goes.
const MOST_DEPTH: usize = 6;

fn list(grant: &Grant, request: &str) -> String {
    let Ok(ListDir { dir, depth }) = serde_json::from_str(request) else {
        return refused("list takes {\"dir\": \"..\", \"depth\": 1}".to_string());
    };
    match grant.readable(&dir) {
        // The files are named under the directory as it was given, which is how the board names them.
        Ok(_) => json!({ "files": sessions::walk(&grant.root(&dir), depth.min(MOST_DEPTH)) }).to_string(),
        Err(why) => refused(why),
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

host_fn!(skbd_write(grant: Grant; request: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(write(&grant, &request))
});

host_fn!(skbd_list(grant: Grant; request: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(list(&grant, &request))
});

/// The longest one wait lasts, so a plugin cannot hold a sweep for long.
const MOST_WAIT: Duration = Duration::from_secs(30);

host_fn!(skbd_wait(_grant: Grant; milliseconds: String) -> String {
    let asked = Duration::from_millis(milliseconds.trim().parse().unwrap_or(0));
    std::thread::sleep(asked.min(MOST_WAIT));
    Ok(String::new())
});

host_fn!(skbd_env(grant: Grant; name: String) -> String {
    let grant = grant.get()?;
    let grant = grant.lock().unwrap();
    Ok(grant.env(&name).unwrap_or_default())
});

/// A plugin that is loaded and ready to be asked.
pub struct Loaded {
    pub manifest: Manifest,
    plugin: extism::Plugin,
}

/// The plugins the board is built with. Each is compiled by this crate's build script.
const BUILT_IN: [(&str, &[u8]); 5] = [
    (include_str!("../../../plugins/github/plugin.json"), include_bytes!(concat!(env!("OUT_DIR"), "/github.wasm"))),
    (include_str!("../../../plugins/linear/plugin.json"), include_bytes!(concat!(env!("OUT_DIR"), "/linear.wasm"))),
    (include_str!("../../../plugins/claude/plugin.json"), include_bytes!(concat!(env!("OUT_DIR"), "/claude.wasm"))),
    (include_str!("../../../plugins/codex/plugin.json"), include_bytes!(concat!(env!("OUT_DIR"), "/codex.wasm"))),
    (include_str!("../../../plugins/git/plugin.json"), include_bytes!(concat!(env!("OUT_DIR"), "/git.wasm"))),
];

/// What the board gives a plugin beyond what its manifest asks for.
#[derive(Clone, Debug, Default)]
pub struct Setup {
    /// What the plugin reads as its config.
    pub config: BTreeMap<String, String>,
    /// The program to run for a name a manifest lists under `exec`, where
    /// the board's settings choose one.
    pub programs: BTreeMap<String, String>,
    /// Where a directory a manifest lists under `read` is, where the board's
    /// settings put it somewhere else.
    pub places: BTreeMap<String, PathBuf>,
    /// Environment variables other plugins ask for, which a program a plugin
    /// runs is not given unless the plugin's own manifest lists them.
    pub withheld: Vec<String>,
    /// Each plugin's settings as the person has them, by plugin name and then
    /// by key. A plugin reads its own as config.
    pub values: BTreeMap<String, BTreeMap<String, String>>,
    /// The plugins the person turned off, which are not loaded.
    pub off: Vec<String>,
}

impl Setup {
    fn is_off(&self, name: &str) -> bool {
        self.off.iter().any(|off| off == name)
    }

    /// What one plugin reads as its config: its own settings, then what the board adds.
    fn config_of(&self, manifest: &Manifest) -> BTreeMap<String, String> {
        let mut config = self.values.get(&manifest.name).cloned().unwrap_or_default();
        config.extend(self.config.clone());
        config
    }

    /// The program to run for each name: what the plugin's own settings
    /// choose, then what the board chose.
    fn programs_of(&self, manifest: &Manifest) -> BTreeMap<String, String> {
        let own = self.values.get(&manifest.name);
        let chosen = manifest.settings.iter().filter_map(|setting| {
            let file = own?.get(&setting.key).filter(|file| !file.is_empty())?;
            Some((setting.program.clone()?, file.clone()))
        });
        chosen.chain(self.programs.clone()).collect()
    }
}

/// What every plugin says of itself, built-in ones first, read without running any.
pub fn manifests(plugins: &Path) -> Vec<Manifest> {
    built_in_manifests().into_iter().chain(listed(plugins).0).collect()
}

/// The manifests of the plugins the board is built with.
pub fn built_in_manifests() -> Vec<Manifest> {
    static BUILT: LazyLock<Vec<Manifest>> =
        LazyLock::new(|| BUILT_IN.iter().filter_map(|(manifest, _)| serde_json::from_str(manifest).ok()).collect());
    BUILT.clone()
}

/// Whether the board is built with a plugin of this name.
pub fn is_built_in(name: &str) -> bool {
    built_in_manifests().iter().any(|manifest| manifest.name == name)
}

/// Whether a plugin reports items, which is what a sweep loads one for.
fn reports(manifest: &Manifest) -> bool {
    manifest.can(Capability::Changes) || manifest.can(Capability::Issues)
}

/// The plugins the board is built with that report items, loaded.
pub fn built_in(home: &Path, setup: &Setup) -> Result<Vec<Loaded>> {
    let mut setup = setup.clone();
    setup.withheld.extend(built_in_manifests().into_iter().flat_map(|manifest| manifest.permissions.env));
    let setup = &setup;
    let mut loaded = Vec::new();
    for (manifest, wasm) in BUILT_IN {
        let manifest: Manifest = serde_json::from_str(manifest).context("a built-in manifest")?;
        if !reports(&manifest) || setup.is_off(&manifest.name) {
            continue;
        }
        let name = manifest.name.clone();
        let ready = ready(manifest, Wasm::data(wasm.to_vec()), home, setup);
        loaded.push(ready.with_context(|| format!("loading the built-in {name} plugin"))?);
    }
    Ok(loaded)
}

/// Load the plugin in a directory. `home` is what a leading `~` in its
/// permissions stands for.
pub fn load(dir: &Path, home: &Path) -> Result<Loaded> {
    load_with(dir, home, &Setup::default())
}

/// `load`, with what the board gives the plugin.
pub fn load_with(dir: &Path, home: &Path, setup: &Setup) -> Result<Loaded> {
    let manifest = manifest_in(dir)?;
    if let Some(why) = manifest.refused() {
        bail!("the plugin in {} cannot be loaded: {why}", grant::shown(dir));
    }
    ready(manifest, Wasm::file(dir.join("plugin.wasm")), home, setup)
        .with_context(|| format!("loading {}", grant::shown(&dir.join("plugin.wasm"))))
}

/// The variables a program this plugin runs is not given: what other plugins
/// ask for and this one does not.
fn withheld_from(manifest: &Manifest, setup: &Setup) -> Vec<String> {
    setup.withheld.iter().filter(|name| !manifest.permissions.env.contains(name)).cloned().collect()
}

/// Make a module ready to be asked, reaching only what its manifest lists.
fn ready(manifest: Manifest, module: Wasm, home: &Path, setup: &Setup) -> Result<Loaded> {
    let mut wasm = extism::Manifest::new([module]).with_config(setup.config_of(&manifest).into_iter());
    // With no host listed the plugin reaches no network at all.
    wasm = match manifest.permissions.hosts.as_slice() {
        [] => wasm.disallow_all_hosts(),
        hosts => wasm.with_allowed_hosts(hosts.iter().cloned()),
    };
    let grant = UserData::new(Grant {
        plugin: manifest.name.clone(),
        permissions: manifest.permissions.clone(),
        home: home.to_path_buf(),
        programs: setup.programs_of(&manifest),
        places: setup.places.clone(),
        withheld: withheld_from(&manifest, setup),
    });
    let plugin = PluginBuilder::new(wasm)
        .with_wasi(false)
        .with_function("skbd_exec", [PTR], [PTR], grant.clone(), skbd_exec)
        .with_function("skbd_read", [PTR], [PTR], grant.clone(), skbd_read)
        .with_function("skbd_list", [PTR], [PTR], grant.clone(), skbd_list)
        .with_function("skbd_write", [PTR], [PTR], grant.clone(), skbd_write)
        .with_function("skbd_wait", [PTR], [PTR], grant.clone(), skbd_wait)
        .with_function("skbd_env", [PTR], [PTR], grant, skbd_env)
        .build()?;
    Ok(Loaded { manifest, plugin })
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
    if is_built_in(&manifest.name) {
        bail!("the board is built with a plugin named {}, so another cannot take that name", manifest.name);
    }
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

/// The starter plugin's files, which a scaffold renames. It needs no crate of Skeinboard's.
const STARTER: [(&str, &str); 3] = [
    ("Cargo.toml", include_str!("../../../plugins/starter/Cargo.toml")),
    ("plugin.json", include_str!("../../../plugins/starter/plugin.json")),
    ("src/lib.rs", include_str!("../../../plugins/starter/src/lib.rs")),
];

/// The example plugin's files, which a scaffold renames when it has the SDK to build on.
const EXAMPLE: [(&str, &str); 2] = [
    ("plugin.json", include_str!("../../../plugins/example/plugin.json")),
    ("src/lib.rs", include_str!("../../../plugins/example/src/lib.rs")),
];

const PROFILE: &str = "\n[profile.release]\nopt-level = \"s\"\nlto = true\nstrip = true\n\n[workspace]\n";

/// Where a scaffolded plugin gets `skbd-plugin-sdk` from, as a Cargo dependency.
/// A URL is a git repository, and anything else is a directory holding the crate.
fn sdk_source(sdk: &str) -> Result<String> {
    let remote = sdk.contains("://") || sdk.starts_with("git@");
    if remote {
        return Ok(format!("{{ git = {} }}", serde_json::to_string(sdk)?));
    }
    let dir = std::fs::canonicalize(sdk).with_context(|| format!("the SDK is not at {sdk}"))?;
    if !dir.join("Cargo.toml").is_file() {
        bail!("{} holds no Cargo.toml; name the directory of the skbd-plugin-sdk crate", grant::shown(&dir));
    }
    Ok(format!("{{ path = {} }}", serde_json::to_string(&grant::shown(&dir))?))
}

/// Write the source of a new plugin named `name` into `dir`, which must not hold anything yet.
/// It builds as it is and reports issues from a file, as a place to start from.
///
/// With `sdk`, the plugin depends on the `skbd-plugin-sdk` crate at that directory or git URL.
/// Without it the plugin declares what it needs itself, so it builds with no checkout of Skeinboard.
pub fn scaffold(name: &str, dir: &Path, sdk: Option<&str>) -> Result<()> {
    let manifest = Manifest { name: name.to_string(), api: skbd_plugin_api::API, ..Manifest::default() };
    if manifest.name.is_empty() || manifest.refused().is_some_and(|why| why.contains("name")) {
        bail!("a plugin's name holds lowercase letters, digits and dashes");
    }
    if dir.read_dir().is_ok_and(|mut entries| entries.next().is_some()) {
        bail!("{} already holds files", grant::shown(dir));
    }
    let ids = name.replace('-', "").to_uppercase();
    let files: Vec<(&str, String)> = match sdk {
        None => STARTER
            .iter()
            .map(|(file, text)| {
                let renamed = text.replace("STARTER", &ids).replace("starter", name);
                (*file, if *file == "Cargo.toml" { renamed + PROFILE } else { renamed })
            })
            .collect(),
        Some(sdk) => {
            let cargo = format!(
                "[package]\nname = \"skbd-plugin-{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 description = \"A Skeinboard plugin.\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\n\
                 extism-pdk = \"1.4\"\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n\
                 skbd-plugin-sdk = {}\n{PROFILE}",
                sdk_source(sdk)?
            );
            let renamed = EXAMPLE.iter().map(|(file, text)| {
                (
                    *file,
                    text.replace("EX-", &format!("{ids}-"))
                        .replace("An example plugin", "A plugin")
                        .replace("example", name),
                )
            });
            std::iter::once(("Cargo.toml", cargo)).chain(renamed).collect()
        }
    };
    for (file, text) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
        std::fs::write(&path, text).with_context(|| format!("writing {}", grant::shown(&path)))?;
    }
    std::fs::write(dir.join(".gitignore"), "target/\nplugin.wasm\n")?;
    Ok(())
}

/// Compile the Rust plugin in `dir` to WebAssembly and put it beside the manifest as `plugin.wasm`.
pub fn build(dir: &Path) -> Result<()> {
    let target = dir.join("target");
    let ran = Command::new("cargo")
        .args(["build", "--release", "--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target)
        .current_dir(dir)
        .stdin(Stdio::null())
        .status()
        .context("cargo could not be started")?;
    if !ran.success() {
        bail!(
            "the plugin did not build; `rustup target add wasm32-unknown-unknown` adds the target when it is missing"
        );
    }
    let out = target.join("wasm32-unknown-unknown/release");
    let built =
        std::fs::read_dir(&out)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "wasm"));
    let Some(built) = built else { bail!("the build left no .wasm in {}", grant::shown(&out)) };
    std::fs::copy(&built, dir.join("plugin.wasm"))?;
    Ok(())
}

/// Where an installed plugin came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    /// The directory or git repository it was installed from.
    pub from: String,
    /// The commit, when it came from a repository.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
}

/// Note beside an installed plugin where it came from.
pub fn note_source(plugins: &Path, name: &str, source: &Source) -> Result<()> {
    let file = plugins.join(name).join("source.json");
    std::fs::write(&file, serde_json::to_string_pretty(source)?)
        .with_context(|| format!("writing {}", grant::shown(&file)))
}

/// Where an installed plugin came from, when that was noted.
pub fn source_of(plugins: &Path, name: &str) -> Option<Source> {
    serde_json::from_str(&std::fs::read_to_string(plugins.join(name).join("source.json")).ok()?).ok()
}

/// A plugin found in a directory, which may or may not be ready to install.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub dir: PathBuf,
    /// What it says of itself. Only a name, from the directory's, when the manifest cannot be read.
    pub manifest: Manifest,
    /// Whether `plugin.wasm` is beside the manifest.
    pub built: bool,
    /// Whether it holds Rust source that `build` can compile.
    pub source: bool,
    /// Why the board will not take it.
    pub problem: Option<String>,
}

/// How far under a directory a plugin is looked for.
const DEEPEST: usize = 4;

/// The plugins in a directory: the directory itself when it holds a manifest,
/// and otherwise every directory under it that does, in path order.
pub fn candidates(root: &Path) -> Vec<Candidate> {
    fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        if dir.join("plugin.json").is_file() {
            found.push(dir.to_path_buf());
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut inner: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') && name != "target" && name != "node_modules"
            })
            .map(|entry| entry.path())
            .collect();
        inner.sort();
        if depth < DEEPEST {
            inner.iter().for_each(|dir| walk(dir, depth + 1, found));
        }
    }
    let mut dirs = Vec::new();
    walk(root, 0, &mut dirs);
    let candidate = |dir: PathBuf| {
        let (manifest, problem) = match manifest_in(&dir) {
            Ok(manifest) => {
                let taken = is_built_in(&manifest.name).then(|| "the board is built with a plugin of that name".into());
                let problem = manifest.refused().or(taken);
                (manifest, problem)
            }
            Err(err) => {
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                (Manifest { name, ..Manifest::default() }, Some(format!("{err:#}")))
            }
        };
        let (built, source) = (dir.join("plugin.wasm").is_file(), dir.join("Cargo.toml").is_file());
        Candidate { dir, manifest, built, source, problem }
    };
    dirs.into_iter().map(candidate).collect()
}

/// Whether a plugin is asked for by the address of a git repository and not by a directory.
pub fn is_remote(from: &str) -> bool {
    ["https://", "ssh://", "file://", "git@"].iter().any(|start| from.starts_with(start))
}

/// Copy a git repository's newest commit into a directory that does not
/// exist yet, and answer with that commit. Nothing in it is run.
pub fn fetch(url: &str, into: &Path) -> Result<String> {
    if !is_remote(url) {
        bail!("{url} is not the address of a git repository: it starts with none of https://, ssh://, file:// or git@");
    }
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        // git must not stop to ask for a password, and must not take an
        // address as a command to run.
        command.args(args).env("GIT_TERMINAL_PROMPT", "0").env("GIT_ALLOW_PROTOCOL", "https:ssh:file");
        command.stdin(Stdio::null()).output().context("git could not be started")
    };
    let cloned = git(&["clone", "--quiet", "--depth", "1", "--", url, &into.to_string_lossy()])?;
    if !cloned.status.success() {
        let why = String::from_utf8_lossy(&cloned.stderr);
        bail!("{url} could not be fetched: {}", why.lines().last().unwrap_or("git failed").trim());
    }
    let head = git(&["-C", &into.to_string_lossy(), "rev-parse", "HEAD"])?;
    Ok(String::from_utf8_lossy(&head.stdout).trim().to_string())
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
pub fn load_all(plugins: &Path, home: &Path, setup: &Setup) -> (Vec<Loaded>, Vec<String>) {
    let setup = &every(plugins, setup);
    let (mut loaded, mut failed) = (Vec::new(), Vec::new());
    for dir in dirs(plugins) {
        if manifest_in(&dir).is_ok_and(|manifest| setup.is_off(&manifest.name)) {
            continue;
        }
        match load_with(&dir, home, setup) {
            Ok(plugin) => loaded.push(plugin),
            Err(err) => failed.push(format!("{err:#}")),
        }
    }
    (loaded, failed)
}

/// A setup that withholds what any plugin asks for, built in or installed.
fn every(plugins: &Path, setup: &Setup) -> Setup {
    let mut setup = setup.clone();
    let known = built_in_manifests().into_iter().chain(listed(plugins).0);
    setup.withheld.extend(known.flat_map(|manifest| manifest.permissions.env));
    setup
}

/// The plugin that takes an action on a ref: the first one that answers for
/// the ref's ids and declares the capability, built-in ones first. Only that
/// one is loaded.
pub fn actor(plugins: &Path, home: &Path, setup: &Setup, target: &str, needs: Capability) -> Result<Loaded> {
    let setup = &every(plugins, setup);
    let takes = |manifest: &Manifest| {
        let own = manifest
            .ids
            .as_ref()
            .is_some_and(|ids| target.to_lowercase().starts_with(&format!("{}:", ids.prefix.to_lowercase())));
        own && manifest.can(needs) && !setup.is_off(&manifest.name)
    };
    for (manifest, wasm) in BUILT_IN {
        let manifest: Manifest = serde_json::from_str(manifest).context("a built-in manifest")?;
        if takes(&manifest) {
            return ready(manifest, Wasm::data(wasm.to_vec()), home, setup);
        }
    }
    for dir in dirs(plugins) {
        if manifest_in(&dir).is_ok_and(|manifest| manifest.refused().is_none() && takes(&manifest)) {
            return load_with(&dir, home, setup);
        }
    }
    bail!("no plugin can do that to {target}")
}

/// The plugin of a name that has a capability, loaded. A built-in one is found first.
fn named(plugins: &Path, home: &Path, setup: &Setup, name: &str, can: Capability) -> Result<Option<Loaded>> {
    let setup = &every(plugins, setup);
    if setup.is_off(name) {
        bail!("the {name} plugin is turned off");
    }
    let is = |manifest: &Manifest| manifest.name == name && manifest.can(can);
    for (manifest, wasm) in BUILT_IN {
        let manifest: Manifest = serde_json::from_str(manifest).context("a built-in manifest")?;
        if is(&manifest) {
            return ready(manifest, Wasm::data(wasm.to_vec()), home, setup).map(Some);
        }
    }
    if manifest_in(&plugins.join(name)).is_ok_and(|m| m.refused().is_none() && is(&m)) {
        return load_with(&plugins.join(name), home, setup).map(Some);
    }
    Ok(None)
}

/// A plugin that keeps a hook of the board's in another program.
pub struct Hook(Loaded);

/// The plugin of a name that takes a hook, loaded.
pub fn hook(plugins: &Path, home: &Path, setup: &Setup, name: &str) -> Result<Hook> {
    match named(plugins, home, setup, name, Capability::Hooks)? {
        Some(loaded) => Ok(Hook(loaded)),
        None => bail!("no plugin named {name} takes a hook"),
    }
}

impl Hook {
    /// Put the hook in so that it runs `command`, or take it out when there is none.
    pub fn set(&mut self, command: Option<&str>) -> Result<Hooked> {
        let hooked: Option<Hooked> = self.0.ask(Capability::Hooks, "set_hooks", &json!({ "command": command }))?;
        hooked.with_context(|| format!("the {} plugin keeps no hook for the board", self.0.manifest.name))
    }

    /// What one run of the hook means, when the plugin says.
    pub fn event(&mut self, event: &Event) -> Result<Option<Happened>> {
        if !self.0.plugin.function_exists("hook_event") {
            return Ok(None);
        }
        self.0.ask(Capability::Hooks, "hook_event", event)
    }
}

/// The agents the plugins add, built-in ones first, by name.
pub fn agents(plugins: &Path) -> Vec<String> {
    manifests(plugins).into_iter().filter(|manifest| manifest.can(Capability::Agent)).map(|m| m.name).collect()
}

/// The agent plugin of a name, loaded. A built-in one is found first.
pub fn agent(plugins: &Path, home: &Path, setup: &Setup, name: &str) -> Result<Plugged> {
    let Some(mut loaded) = named(plugins, home, setup, name, Capability::Agent)? else {
        bail!("no plugin adds an agent named {name}")
    };
    let about: About = loaded.ask(Capability::Agent, "about", &json!({}))?;
    if about.bin.is_empty() {
        bail!("the {name} plugin names no program for its agent");
    }
    let title = if about.title.is_empty() { name.to_string() } else { about.title.clone() };
    let places = Grant {
        plugin: name.to_string(),
        permissions: loaded.manifest.permissions.clone(),
        home: home.to_path_buf(),
        programs: BTreeMap::new(),
        places: setup.places.clone(),
        withheld: Vec::new(),
    };
    Ok(Plugged(Arc::new(Agent { places, name: name.to_string(), title, about, plugin: Mutex::new(loaded) })))
}

/// What an agent can be doing, as a plugin says it.
const STATES: [&str; 4] = ["working", "blocked", "idle", "gone"];

struct Agent {
    /// Where the files the manifest names are.
    places: Grant,
    name: String,
    title: String,
    about: About,
    plugin: Mutex<Loaded>,
}

/// An agent a plugin adds, as the board asks about it. A copy shares the one loaded plugin.
#[derive(Clone)]
pub struct Plugged(Arc<Agent>);

impl Plugged {
    /// The plugin's answer, or the answer of an agent that has nothing to
    /// say when the plugin has no such function or fails.
    fn ask<Q: Serialize, A: DeserializeOwned + Default>(&self, function: &str, request: &Q) -> A {
        let mut plugin = self.0.plugin.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !plugin.plugin.function_exists(function) {
            return A::default();
        }
        plugin.ask(Capability::Agent, function, request).unwrap_or_default()
    }

    fn of_file<A: DeserializeOwned + Default>(&self, function: &str, file: &Path) -> A {
        self.ask(function, &json!({ "file": file }))
    }
}

fn asked(first: &str, opts: &ArgOpts) -> Asked {
    Asked {
        first: first.to_string(),
        settings: opts.settings.map(str::to_string),
        prompt: opts.prompt.map(str::to_string),
    }
}

impl Adapter for Plugged {
    fn name(&self) -> &str {
        &self.0.name
    }

    fn title(&self) -> &str {
        &self.0.title
    }

    fn session_name(&self, file: &Path) -> Option<String> {
        self.of_file("session_name", file)
    }

    fn bin(&self) -> &str {
        &self.0.about.bin
    }

    fn takes_settings(&self) -> bool {
        self.0.about.takes_settings
    }

    fn prompt_args(&self, prompt: &str, opts: &ArgOpts) -> Vec<String> {
        self.ask("prompt_args", &asked(prompt, opts))
    }

    fn resume_args(&self, id: &str, opts: &ArgOpts) -> Vec<String> {
        self.ask("resume_args", &asked(id, opts))
    }

    fn session_here(&self) -> Option<String> {
        self.ask("session_here", &json!({}))
    }

    fn transcripts(&self) -> Vec<Transcript> {
        self.ask("transcripts", &json!({}))
    }

    fn opening(&self, file: &Path) -> Opening {
        self.of_file("opening", file)
    }

    fn said(&self, file: &Path) -> Vec<Said> {
        self.of_file("said", file)
    }

    fn hosted_args(&self) -> Vec<String> {
        self.ask("hosted_args", &json!({}))
    }

    fn activity(&self, file: &Path) -> Option<Activity> {
        self.of_file("activity", file)
    }

    fn usage(&self) -> Vec<Plan> {
        self.ask("usage", &json!({}))
    }

    fn settings(&self, command: &str) -> Option<String> {
        self.ask("settings", &json!({ "command": command }))
    }

    fn asking(&self, event: &str) -> Option<Asking> {
        self.ask::<_, Option<Asking>>("asking", &json!({ "event": event }))
    }

    fn turn_away(&self, reason: &str) -> Option<String> {
        self.ask("turn_away", &json!({ "reason": reason }))
    }

    fn hook_state(&self, event: &str) -> Option<&'static str> {
        let told: Option<String> = self.ask("hook_state", &json!({ "event": event }));
        STATES.into_iter().find(|state| told.as_deref() == Some(state))
    }

    fn set_hooks(&self, command: Option<&str>) -> Option<Hooked> {
        let mut hooked: Hooked = self.ask::<_, Option<Hooked>>("set_hooks", &json!({ "command": command }))?;
        // The plugin names the file as its manifest does. A person is told where it is.
        hooked.file = grant::shown(&self.0.places.root(&hooked.file));
        Some(hooked)
    }

    fn state(&self, file: &Path) -> Option<&'static str> {
        let told: Option<String> = self.of_file("state", file);
        STATES.into_iter().find(|state| told.as_deref() == Some(state))
    }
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
        // The plugin's own words are the error. Whoever reports it names the plugin.
        let answer: String = self.plugin.call(function, request.as_str()).map_err(|err| {
            // A failure that stops the sweep crosses as text and is made whole again here.
            match Failure::read(&err.to_string()) {
                Some(failure) => anyhow::Error::new(failure),
                None => err,
            }
        })?;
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

    /// A plugin that only knows its own items leaves the function out.
    fn for_task(&mut self, items: &[Ref]) -> Result<Scanned> {
        if self.plugin.function_exists("for_task") {
            return self.ask(self.source(), "for_task", &json!({ "items": items }));
        }
        let prefix =
            self.manifest.ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase())).unwrap_or_default();
        let own: Vec<String> =
            items.iter().map(|item| item.r#ref.clone()).filter(|r| r.to_lowercase().starts_with(&prefix)).collect();
        if own.is_empty() { Ok(Scanned::default()) } else { self.fetch(&own) }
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

    /// A plugin whose system meters nothing leaves the function out.
    fn spent(&mut self) -> Spent {
        if !self.plugin.function_exists("spent") {
            return Spent::default();
        }
        self.ask(self.source(), "spent", &json!({})).unwrap_or_default()
    }

    fn allowance(&mut self) -> Option<serde_json::Value> {
        if !self.plugin.function_exists("allowance") {
            return None;
        }
        self.ask(self.source(), "allowance", &json!({})).ok().flatten()
    }

    fn usage(&mut self) -> Vec<Plan> {
        if !self.plugin.function_exists("usage") {
            return Vec::new();
        }
        self.ask(self.source(), "usage", &json!({})).unwrap_or_default()
    }
}

impl Actor for Loaded {
    fn act(&mut self, action: &Action) -> Result<Done> {
        self.ask(action.needs(), "act", action)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_is_handed_its_own_settings_and_a_setting_can_place_a_program() {
        let manifest: Manifest = serde_json::from_value(json!({
            "name": "tracker",
            "permissions": { "exec": ["jira"] },
            "settings": [{ "key": "bin", "program": "jira" }, { "key": "site" }],
        }))
        .unwrap();
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
        };
        let mut setup = Setup {
            config: map(&[("retry", "1")]),
            programs: map(&[("gh", "/bin/gh")]),
            values: [
                ("tracker", map(&[("bin", "/opt/jira"), ("site", "t.example")])),
                ("other", map(&[("token", "x")])),
            ]
            .into_iter()
            .map(|(plugin, values)| (plugin.to_string(), values))
            .collect(),
            ..Setup::default()
        };
        assert_eq!(
            setup.config_of(&manifest),
            map(&[("bin", "/opt/jira"), ("retry", "1"), ("site", "t.example")]),
            "another plugin's settings are not its to read"
        );
        assert_eq!(setup.programs_of(&manifest), map(&[("gh", "/bin/gh"), ("jira", "/opt/jira")]));
        setup.programs.insert("jira".into(), "/board/jira".into());
        assert_eq!(setup.programs_of(&manifest)["jira"], "/board/jira", "what the board chose wins");
        setup.values.get_mut("tracker").unwrap().insert("bin".into(), String::new());
        setup.programs.remove("jira");
        assert!(!setup.programs_of(&manifest).contains_key("jira"), "an empty setting places nothing");
    }

    #[test]
    fn a_plugin_that_is_off_is_not_loaded_and_plugins_are_found_under_a_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let off = Setup { off: vec!["linear".into(), "claude".into()], ..Setup::default() };
        let names: Vec<String> = built_in(tmp.path(), &off).unwrap().into_iter().map(|p| p.manifest.name).collect();
        assert_eq!(names, ["github"]);
        let refused = agent(tmp.path(), tmp.path(), &off, "claude").err().unwrap();
        assert_eq!(format!("{refused:#}"), "the claude plugin is turned off");
        let unowned = actor(tmp.path(), tmp.path(), &off, "linear:NXC-1", Capability::IssueActions).err().unwrap();
        assert_eq!(format!("{unowned:#}"), "no plugin can do that to linear:NXC-1");

        let put = |dir: &str, name: &str, files: &[&str]| {
            let dir = tmp.path().join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let manifest = json!({ "name": name, "api": 1, "capabilities": ["agent"] });
            std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
            files.iter().for_each(|file| std::fs::write(dir.join(file), b"").unwrap());
        };
        put("repo/a", "a", &["plugin.wasm"]);
        put("repo/deep/b", "b", &["Cargo.toml"]);
        put("repo/a/inner", "inner", &[]);
        put("repo/target/c", "c", &[]);
        put("repo/.hidden/d", "d", &[]);
        put("repo/taken", "github", &["plugin.wasm"]);
        std::fs::write(tmp.path().join("repo/deep/b/plugin.json"), "{").unwrap();
        let found = candidates(&tmp.path().join("repo"));
        let seen: Vec<(&str, bool, bool, bool)> =
            found.iter().map(|c| (c.manifest.name.as_str(), c.built, c.source, c.problem.is_some())).collect();
        assert_eq!(seen, [("a", true, false, false), ("b", false, true, true), ("github", true, false, true)]);
        assert_eq!(candidates(&tmp.path().join("repo/a")).len(), 1, "a folder that is a plugin is the one plugin");

        assert!(is_remote("https://github.com/o/r") && is_remote("git@github.com:o/r.git"));
        for odd in ["ext::sh -c true", "--upload-pack=x", "o/r", "/tmp/x"] {
            assert!(!is_remote(odd), "{odd}");
            assert!(fetch(odd, &tmp.path().join("never")).is_err());
        }
        assert!(!tmp.path().join("never").exists());
    }

    #[test]
    fn a_program_a_plugin_runs_is_not_given_what_another_plugin_asks_for() {
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var("SKBD_TEST_ANOTHERS_TOKEN", "leaked") };
        let permissions = skbd_plugin_api::Permissions { exec: vec!["sh".into()], ..Default::default() };
        let mut grant = Grant {
            plugin: "p".into(),
            permissions,
            home: PathBuf::from("/"),
            programs: BTreeMap::new(),
            places: BTreeMap::new(),
            withheld: Vec::new(),
        };
        let request = r#"{"program":"sh","args":["-c","echo got:$SKBD_TEST_ANOTHERS_TOKEN"]}"#;
        assert!(exec(&grant, request).contains("got:leaked"), "a program gets the board's environment");
        grant.withheld.push("SKBD_TEST_ANOTHERS_TOKEN".into());
        assert!(exec(&grant, request).contains("got:\\n"), "{}", exec(&grant, request));
    }

    #[test]
    fn the_github_plugin_runs_gh_without_the_linear_token() {
        let manifests = built_in_manifests();
        let setup = Setup {
            withheld: manifests.iter().flat_map(|manifest| manifest.permissions.env.clone()).collect(),
            ..Setup::default()
        };
        let named = |name: &str| manifests.iter().find(|manifest| manifest.name == name).unwrap();
        assert!(withheld_from(named("github"), &setup).contains(&"LINEAR_TOKEN".to_string()));
        let kept = withheld_from(named("linear"), &setup);
        assert!(!kept.contains(&"LINEAR_TOKEN".to_string()), "a plugin keeps what its own manifest lists");
    }
}
