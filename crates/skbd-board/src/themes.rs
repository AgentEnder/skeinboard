//! Theme packs.
//!
//! A pack is a directory holding `theme.json` and the images and sounds it
//! names. Packs are data, never code, so one can be installed from anywhere
//! without trusting it. The manifest is validated, and every asset path is
//! confined to the pack's own directory.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use skbd_config::config;

/// The columns a pack has to dress.
pub const LANES: &[&str] = &["todo", "active", "mine", "review", "community"];
const OPTIONAL_LANES: &[&str] = &["todo", "active", "mine", "review", "community", "ready"];
/// The icons a pack has to carry.
pub const ICON_SLOTS: &[&str] = &["todo", "active", "mine", "review", "community", "done", "scan", "logo"];
/// The sounds a pack may carry.
pub const SFX_SLOTS: &[&str] = &["move", "lane", "act", "alert", "scan", "error", "hover", "press", "start"];
const MOTIONS: &[&str] = &["spin", "pulse", "bob"];
const SELECTIONS: &[&str] = &["reticle", "outline", "glow"];
const DENSITIES: &[&str] = &["cozy", "compact"];
const CHROMES: &[&str] = &["glass", "solid", "window"];
const EDGES: &[&str] = &["soft", "hard"];
const FOOTERS: &[&str] = &["plain", "taskbar"];
/// The text a pack may name a font for.
const FONT_SLOTS: &[&str] = &["heading", "body"];

/// The file types a pack may serve, each with its media type.
pub const TYPES: &[(&str, &str)] = &[
    (".svg", "image/svg+xml"),
    (".png", "image/png"),
    (".webp", "image/webp"),
    (".gif", "image/gif"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".wav", "audio/wav"),
    (".mp3", "audio/mpeg"),
    (".ogg", "audio/ogg"),
    (".mp4", "video/mp4"),
    (".webm", "video/webm"),
    (".ttf", "font/ttf"),
    (".otf", "font/otf"),
];
const IMAGE: &[&str] = &[".svg", ".png", ".webp", ".gif", ".jpg", ".jpeg"];
const AUDIO: &[&str] = &[".wav", ".mp3", ".ogg"];
const BACKDROP: &[&str] = &[".svg", ".png", ".webp", ".gif", ".jpg", ".jpeg", ".mp4", ".webm"];
const FONT: &[&str] = &[".ttf", ".otf"];
/// A skin's pictures are cut up pixel by pixel, so they are not drawings.
const SKIN: &[&str] = &[".png", ".webp", ".gif", ".jpg", ".jpeg"];
/// The parts of the board a skin may dress.
const SKIN_PARTS: &[&str] = &["column", "bar", "card", "button", "primary", "start", "strip"];
const SIDES: &[&str] = &["left", "right"];
const FILLS: &[&str] = &["stretch", "tile"];

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").expect("a valid pattern"));
static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^--[a-z0-9-]+$").expect("a valid pattern"));

/// The packs that ship with the board. An installed app carries its own copy,
/// and a build run from a checkout reads the checkout's.
pub fn builtin_dir() -> PathBuf {
    config::installed()
        .map(|app| app.themes)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("themes"))
}

/// Your own packs, where the `themesDir` setting says they are.
pub fn user_dir() -> PathBuf {
    config::path("themesDir").unwrap_or_else(|| config::store_dir().join("themes"))
}

/// An absolute path with its `.` and `..` parts worked out, without reading the disk.
fn resolve(path: &Path) -> PathBuf {
    let full =
        if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// A path's extension with its dot, in lower case. Empty when it has none.
fn extname(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    match name.rfind('.') {
        Some(at) if at > 0 => name[at..].to_lowercase(),
        _ => String::new(),
    }
}

/// The absolute path of a pack's asset, or `None` when the path leaves the pack.
///
/// A pack comes from someone else, so `../../.ssh/id_rsa` in a manifest or a
/// request has to resolve to nothing and never to the file.
pub fn resolve_asset(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || Path::new(rel).is_absolute() {
        return None;
    }
    let root = resolve(dir);
    let full = resolve(&root.join(rel));
    if full == root || !full.starts_with(&root) {
        return None;
    }
    let ext = extname(&full.to_string_lossy());
    TYPES.iter().any(|(known, _)| *known == ext).then_some(full)
}

/// A field of an object. Anything that is not an object has no fields.
fn get<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    v?.as_object()?.get(key)
}

/// Whether a manifest value counts as given.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// A manifest value as it reads inside a message.
fn shown(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let parts: Vec<String> =
                items.iter().map(|i| if i.is_null() { String::new() } else { shown(Some(i)) }).collect();
            parts.join(",")
        }
        Some(Value::Object(_)) => "[object Object]".to_string(),
        Some(Value::Number(n)) => n.as_f64().map_or_else(|| n.to_string(), |f| f.to_string()),
        Some(other) => other.to_string(),
    }
}

/// A manifest value as JSON.
fn quoted(v: Option<&Value>) -> String {
    v.map_or_else(|| "undefined".to_string(), Value::to_string)
}

/// The named values of a map, or the numbered ones of a list or a text.
fn entries(v: Option<&Value>) -> Vec<(String, Value)> {
    match v {
        Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(Value::Array(items)) => items.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Some(Value::String(s)) => {
            s.chars().enumerate().map(|(i, c)| (i.to_string(), Value::String(c.to_string()))).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether a value that was given is a share between 0 and 1.
fn unit(v: &Value) -> bool {
    let n = match v {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        Value::String(s) if s.trim().is_empty() => Some(0.0),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Array(items) if items.is_empty() => Some(0.0),
        _ => None,
    };
    n.is_some_and(|n| (0.0..=1.0).contains(&n))
}

/// Check one asset a manifest names.
fn asset(problems: &mut Vec<String>, dir: Option<&Path>, label: &str, rel: Option<&Value>, kinds: &[&str]) {
    let full = match dir {
        Some(dir) => rel.and_then(Value::as_str).and_then(|rel| resolve_asset(dir, rel)),
        None => truthy(rel).then(|| PathBuf::from(shown(rel))),
    };
    let Some(full) = full else {
        return problems.push(format!("{label}: {} is not a path inside the pack", quoted(rel)));
    };
    let rel = shown(rel);
    if !kinds.contains(&extname(&rel).as_str()) {
        return problems.push(format!("{label}: {rel} is not one of {}", kinds.join(" ")));
    }
    if dir.is_some() && !full.exists() {
        problems.push(format!("{label}: {rel} does not exist"));
    }
}

/// Every problem with a manifest, so a broken pack is fixed in one pass.
///
/// With a `dir` the pack's files are checked too. Without one only the
/// manifest is.
pub fn validate(manifest: &Value, dir: Option<&Path>) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();
    if !manifest.is_object() && !manifest.is_array() {
        return vec!["theme.json is not an object".to_string()];
    }
    let m = Some(manifest);
    let field = |key: &str| get(m, key);

    if field("schema").and_then(Value::as_f64) != Some(1.0) {
        problems.push(format!("schema must be 1, got {}", quoted(field("schema"))));
    }
    let id = field("id");
    let id_text = if id.is_none_or(Value::is_null) { String::new() } else { shown(id) };
    if !ID.is_match(&id_text) {
        problems.push("id must be lowercase letters, digits and dashes".to_string());
    }
    if let Some(dir) = dir {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if id.and_then(Value::as_str) != Some(name.as_str()) {
            problems.push(format!("id \"{}\" does not match its directory", shown(id)));
        }
    }
    if !field("name").and_then(Value::as_str).is_some_and(|name| !name.is_empty()) {
        problems.push("name is required".to_string());
    }
    if let Some(collection) = field("collection") {
        let named = collection.as_str().is_some_and(|name| !name.trim().is_empty() && name.chars().count() <= 40);
        if !named {
            problems.push("collection must be a name of 1 to 40 characters".to_string());
        }
    }

    for (key, value) in entries(field("tokens")) {
        if !TOKEN.is_match(&key) {
            problems.push(format!("token {key} is not a custom property"));
        }
        if !value.as_str().is_some_and(|text| !text.contains([';', '{', '}', '<', '>'])) {
            problems.push(format!("token {key} has an unsafe value"));
        }
    }

    for (slot, family) in entries(field("fonts")) {
        if slot == "files" {
            match family.as_array() {
                Some(files) => {
                    for (i, file) in files.iter().enumerate() {
                        asset(&mut problems, dir, &format!("fonts.files[{i}]"), Some(file), FONT);
                    }
                }
                None => problems.push("fonts.files must be a list of font files".to_string()),
            }
        } else if !FONT_SLOTS.contains(&slot.as_str()) {
            problems.push(format!("fonts.{slot} is not one of {}, files", FONT_SLOTS.join(", ")));
        } else if !family.as_str().is_some_and(|name| !name.trim().is_empty()) {
            problems.push(format!("fonts.{slot} must be the name of a font"));
        }
    }

    let skin = field("skin");
    if get(skin, "scale").is_some_and(|scale| !scale.as_f64().is_some_and(|s| s > 0.0)) {
        problems.push("skin.scale must be a number above 0".to_string());
    }
    if get(skin, "controlsSide").is_some_and(|side| !side.as_str().is_some_and(|s| SIDES.contains(&s))) {
        problems.push(format!("skin.controlsSide must be one of {}", SIDES.join(", ")));
    }
    if let Some(controls) = get(skin, "controls") {
        asset(&mut problems, dir, "skin.controls", Some(controls), SKIN);
    }
    for (name, part) in entries(get(skin, "parts")) {
        let at = format!("skin.parts.{name}");
        if !SKIN_PARTS.contains(&name.as_str()) {
            problems.push(format!("{at} is not one of {}", SKIN_PARTS.join(", ")));
            continue;
        }
        let part = Some(&part);
        asset(&mut problems, dir, &format!("{at}.src"), get(part, "src"), SKIN);
        let whole = |n: &Value| n.as_u64().is_some();
        if !get(part, "slice").and_then(Value::as_array).is_some_and(|s| s.len() == 4 && s.iter().all(whole)) {
            problems.push(format!("{at}.slice must be four whole numbers: top, right, bottom, left"));
        }
        if get(part, "fill").is_some_and(|fill| !fill.as_str().is_some_and(|f| FILLS.contains(&f))) {
            problems.push(format!("{at}.fill must be one of {}", FILLS.join(", ")));
        }
    }

    let icons = field("icons");
    for slot in ICON_SLOTS {
        if !truthy(get(icons, slot)) {
            problems.push(format!("icons.{slot} is required"));
        } else {
            asset(&mut problems, dir, &format!("icons.{slot}"), get(icons, slot), IMAGE);
        }
    }
    for (slot, rel) in entries(field("sfx")) {
        if !SFX_SLOTS.contains(&slot.as_str()) {
            problems.push(format!("sfx.{slot} is not a known sound"));
        } else {
            asset(&mut problems, dir, &format!("sfx.{slot}"), Some(&rel), AUDIO);
        }
    }
    // `ready` is a column a pack may dress but does not have to. Without it the
    // board borrows the pack's `done` icon.
    if let Some(ready) = get(icons, "ready") {
        asset(&mut problems, dir, "icons.ready", Some(ready), IMAGE);
    }
    for (lane, rel) in entries(field("laneSfx")) {
        if !OPTIONAL_LANES.contains(&lane.as_str()) {
            problems.push(format!("laneSfx.{lane} is not a column"));
        } else {
            asset(&mut problems, dir, &format!("laneSfx.{lane}"), Some(&rel), AUDIO);
        }
    }
    for (lane, motion) in entries(field("motion")) {
        if !OPTIONAL_LANES.contains(&lane.as_str()) || !motion.as_str().is_some_and(|m| MOTIONS.contains(&m)) {
            problems.push(format!("motion.{lane}: {} is not valid", shown(Some(&motion))));
        }
    }

    let layout = field("layout");
    let one_of = |key: &str, known: &[&str]| {
        let chosen = get(layout, key);
        truthy(chosen) && !chosen.and_then(Value::as_str).is_some_and(|c| known.contains(&c))
    };
    // Column order is deliberately not a pack's to choose. Where a column sits is
    // muscle memory, and a theme picked at random must not move it.
    if truthy(get(layout, "columns")) {
        problems.push("layout.columns is not supported: column order is fixed".to_string());
    }
    if one_of("selection", SELECTIONS) {
        problems.push(format!("layout.selection must be one of {}", SELECTIONS.join(", ")));
    }
    if get(layout, "pixelArt").is_some_and(|p| !p.is_boolean()) {
        problems.push("layout.pixelArt must be true or false".to_string());
    }
    if one_of("density", DENSITIES) {
        problems.push(format!("layout.density must be one of {}", DENSITIES.join(", ")));
    }
    if one_of("chrome", CHROMES) {
        problems.push(format!("layout.chrome must be one of {}", CHROMES.join(", ")));
    }
    if one_of("edges", EDGES) {
        problems.push(format!("layout.edges must be one of {}", EDGES.join(", ")));
    }
    if one_of("footer", FOOTERS) {
        problems.push(format!("layout.footer must be one of {}", FOOTERS.join(", ")));
    }
    let off_unit = |v: Option<&Value>| v.is_some_and(|v| !unit(v));
    if off_unit(field("volume")) {
        problems.push("volume must be 0 to 1".to_string());
    }
    if field("music").is_some_and(|music| !music.is_array()) {
        problems.push("music must be a list of tracks".to_string());
    }
    for (i, entry) in field("music").and_then(Value::as_array).into_iter().flatten().enumerate() {
        if !entry.is_string() && !entry.is_object() && !entry.is_array() {
            problems.push(format!("music[{i}] must be a path or an object with a src"));
            continue;
        }
        let src = if entry.is_string() { Some(entry) } else { get(Some(entry), "src") };
        asset(&mut problems, dir, &format!("music[{i}].src"), src, AUDIO);
        if off_unit(get(Some(entry), "volume")) {
            problems.push(format!("music[{i}].volume must be 0 to 1"));
        }
    }
    if field("backdrop").is_some() {
        problems.push("backdrop is now a list: use backdrops".to_string());
    }
    if field("backdrops").is_some_and(|backdrops| !backdrops.is_array()) {
        problems.push("backdrops must be a list".to_string());
    }
    for (i, entry) in field("backdrops").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let at = format!("backdrops[{i}]");
        if !entry.is_string() && !entry.is_object() && !entry.is_array() {
            problems.push(format!("{at} must be a path or an object with a src"));
            continue;
        }
        let b = Some(entry);
        let src = if entry.is_string() { b } else { get(b, "src") };
        asset(&mut problems, dir, &format!("{at}.src"), src, BACKDROP);
        // What a video settles on has to be a still, or it would never settle.
        if let Some(then) = get(b, "then") {
            asset(&mut problems, dir, &format!("{at}.then"), Some(then), IMAGE);
        }
        if get(b, "loop").is_some_and(|l| !l.is_boolean()) {
            problems.push(format!("{at}.loop must be true or false"));
        }
        if get(b, "tile").is_some_and(|t| !t.is_boolean()) {
            problems.push(format!("{at}.tile must be true or false"));
        }
        if off_unit(get(b, "dim")) {
            problems.push(format!("{at}.dim must be 0 to 1"));
        }
    }
    if off_unit(field("backdropDim")) {
        problems.push("backdropDim must be 0 to 1".to_string());
    }
    if off_unit(field("musicVolume")) {
        problems.push("musicVolume must be 0 to 1".to_string());
    }

    problems
}

/// One pack on disk, with what is wrong with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pack {
    pub dir: PathBuf,
    pub id: String,
    /// `None` when `theme.json` cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<Value>,
    pub problems: Vec<String>,
    /// `builtin` or `user`, once the pack was found by `discover`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
}

/// Read and check the pack in a directory.
pub fn read_pack(dir: &Path) -> Pack {
    let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let manifest = std::fs::read_to_string(dir.join("theme.json"))
        .map_err(|err| err.to_string())
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|err| err.to_string()));
    match manifest {
        Ok(manifest) => {
            let problems = validate(&manifest, Some(dir));
            Pack { dir: dir.to_path_buf(), id, manifest: Some(manifest), problems, source: None }
        }
        Err(err) => Pack {
            dir: dir.to_path_buf(),
            id,
            manifest: None,
            problems: vec![format!("theme.json: {err}")],
            source: None,
        },
    }
}

/// Every pack under these roots. A later root's pack replaces an earlier one
/// with the same id, so a user pack replaces a built-in one.
pub fn discover(roots: &[PathBuf]) -> Vec<Pack> {
    let builtin = builtin_dir();
    let mut packs: Vec<Pack> = Vec::new();
    for root in roots {
        let Ok(listed) = std::fs::read_dir(root) else { continue };
        let mut names: Vec<String> = listed.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for name in names {
            let dir = root.join(&name);
            if !dir.join("theme.json").exists() {
                continue;
            }
            let source = if *root == builtin { "builtin" } else { "user" };
            let pack = Pack { source: Some(source), ..read_pack(&dir) };
            match packs.iter_mut().find(|p| p.id == name) {
                Some(had) => *had = pack,
                None => packs.push(pack),
            }
        }
    }
    packs
}

/// Every pack on disk, the built-in ones and then yours.
pub fn discover_all() -> Vec<Pack> {
    discover(&[builtin_dir(), user_dir()])
}

/// The packs under these roots that have no problems.
pub fn usable(roots: &[PathBuf]) -> Vec<Pack> {
    discover(roots).into_iter().filter(|p| p.problems.is_empty()).collect()
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copy a pack into `root`, refusing one that does not validate. The pack that
/// comes back says where it is now, or what is wrong with it.
pub fn install(from: &Path, root: &Path) -> Result<Pack> {
    let pack = read_pack(&resolve(from));
    if !pack.problems.is_empty() {
        return Ok(pack);
    }
    let to = root.join(&pack.id);
    if to.exists() {
        std::fs::remove_dir_all(&to)?;
    }
    copy_dir(&pack.dir, &to)?;
    Ok(Pack { dir: to, ..pack })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn skein() -> PathBuf {
        builtin_dir().join("skein")
    }

    fn good() -> Value {
        serde_json::from_str(&std::fs::read_to_string(skein().join("theme.json")).unwrap()).unwrap()
    }

    /// The shipped manifest with some of its fields replaced.
    fn with(over: Value) -> Value {
        let mut manifest = good();
        manifest.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
        manifest
    }

    #[test]
    fn a_pack_may_name_its_collection() {
        let collection = |name: Value| validate(&with(json!({ "collection": name })), None);
        assert_eq!(collection(json!("Classic OS")), Vec::<String>::new());
        for bad in [json!(""), json!("  "), json!(7), json!("x".repeat(41))] {
            assert_eq!(collection(bad), ["collection must be a name of 1 to 40 characters"]);
        }
    }

    #[test]
    fn two_packs_ship() {
        let builtin = discover(&[builtin_dir()]);
        let ids: Vec<&str> = builtin.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.join(","), "skein,slate");
        // And every one validates.
        let broken: Vec<(&str, &Vec<String>)> =
            builtin.iter().filter(|p| !p.problems.is_empty()).map(|p| (p.id.as_str(), &p.problems)).collect();
        assert!(broken.is_empty(), "{broken:?}");
        assert!(builtin.iter().all(|p| p.source == Some("builtin")));
    }

    #[test]
    fn an_asset_inside_the_pack_resolves() {
        assert!(resolve_asset(&skein(), "icons/yarn-ball.svg").is_some());
        // A path that climbs out does not.
        assert_eq!(resolve_asset(&skein(), "../../package.json"), None);
        // Nor does an absolute one.
        assert_eq!(resolve_asset(&skein(), "/etc/passwd"), None);
        // Nor a sibling pack.
        assert_eq!(resolve_asset(&skein(), "../slate/icons/ring.svg"), None);
        // Nor a file type a pack has no business serving.
        assert_eq!(resolve_asset(&skein(), "theme.json"), None);
    }

    #[test]
    fn the_shipped_manifest_has_no_problems() {
        assert_eq!(validate(&good(), Some(&skein())), Vec::<String>::new());
    }

    #[test]
    fn a_token_that_could_break_out_of_its_declaration_is_refused() {
        let manifest = with(json!({ "tokens": { "--bg": "red; } body { display: none" } }));
        assert_eq!(validate(&manifest, Some(&skein())), ["token --bg has an unsafe value"]);
    }

    #[test]
    fn a_missing_icon_slot_is_named() {
        let mut manifest = good();
        manifest["icons"].as_object_mut().unwrap().remove("mine");
        assert_eq!(validate(&manifest, Some(&skein())), ["icons.mine is required"]);
    }

    #[test]
    fn an_icon_outside_the_pack_is_refused() {
        let mut manifest = good();
        manifest["icons"]["logo"] = json!("../../secret.png");
        assert_eq!(
            validate(&manifest, Some(&skein())),
            ["icons.logo: \"../../secret.png\" is not a path inside the pack"]
        );
    }

    #[test]
    fn a_pack_may_not_reorder_the_columns() {
        let manifest = with(json!({ "layout": { "columns": ["mine", "active", "review", "todo"] } }));
        assert_eq!(validate(&manifest, Some(&skein())), ["layout.columns is not supported: column order is fixed"]);
    }

    #[test]
    fn a_pack_chooses_its_chrome_from_the_known_ones() {
        let chrome = |name: &str| validate(&with(json!({ "layout": { "chrome": name } })), Some(&skein()));
        assert_eq!(chrome("window"), Vec::<String>::new());
        assert_eq!(chrome("brushed"), ["layout.chrome must be one of glass, solid, window"]);
    }

    #[test]
    fn a_pack_chooses_its_edges_and_its_footer_from_the_known_ones() {
        let layout = |layout: Value| validate(&with(json!({ "layout": layout })), Some(&skein()));
        assert_eq!(layout(json!({ "edges": "hard", "footer": "taskbar" })), Vec::<String>::new());
        assert_eq!(layout(json!({ "edges": "sharp" })), ["layout.edges must be one of soft, hard"]);
        assert_eq!(layout(json!({ "footer": "dock" })), ["layout.footer must be one of plain, taskbar"]);
    }

    #[test]
    fn a_pack_names_fonts_for_the_text_it_knows() {
        let fonts = |fonts: Value| validate(&with(json!({ "fonts": fonts })), Some(&skein()));
        assert_eq!(fonts(json!({ "heading": "Trebuchet MS", "body": "Tahoma" })), Vec::<String>::new());
        assert_eq!(fonts(json!({ "title": "Tahoma" })), ["fonts.title is not one of heading, body, files"]);
        assert_eq!(fonts(json!({ "heading": 12 })), ["fonts.heading must be the name of a font"]);
    }

    #[test]
    fn a_pack_may_bring_its_own_font_files() {
        let fonts = |fonts: Value| validate(&with(json!({ "fonts": fonts })), None);
        assert_eq!(
            fonts(json!({ "heading": "Face", "files": ["fonts/face.ttf", "fonts/face-bold.otf"] })),
            Vec::<String>::new()
        );
        assert_eq!(fonts(json!({ "files": "fonts/face.ttf" })), ["fonts.files must be a list of font files"]);
        assert_eq!(
            fonts(json!({ "files": ["fonts/face.woff"] })),
            ["fonts.files[0]: fonts/face.woff is not one of .ttf .otf"]
        );
    }

    #[test]
    fn a_skin_names_pictures_and_how_they_are_cut() {
        let skin = |skin: Value| validate(&with(json!({ "skin": skin })), None);
        let bar = json!({ "src": "skin/bar.png", "slice": [4, 6, 2, 6], "fill": "tile" });
        assert_eq!(
            skin(
                json!({ "scale": 2, "controls": "skin/controls.png", "controlsSide": "left", "parts": { "bar": bar } })
            ),
            Vec::<String>::new()
        );
        assert_eq!(skin(json!({ "controlsSide": "top" })), ["skin.controlsSide must be one of left, right"]);
        assert_eq!(
            skin(json!({ "parts": { "footer": { "src": "skin/x.png", "slice": [1, 1, 1, 1] } } })),
            ["skin.parts.footer is not one of column, bar, card, button, primary, start, strip"]
        );
        assert_eq!(
            skin(
                json!({ "scale": 0, "parts": { "card": { "src": "skin/card.svg", "slice": [1, 1], "fill": "cover" } } })
            ),
            [
                "skin.scale must be a number above 0",
                "skin.parts.card.src: skin/card.svg is not one of .png .webp .gif .jpg .jpeg",
                "skin.parts.card.slice must be four whole numbers: top, right, bottom, left",
                "skin.parts.card.fill must be one of stretch, tile",
            ]
        );
    }

    #[test]
    fn a_backdrop_may_be_a_tile() {
        let tile = |tile: Value| {
            validate(&with(json!({ "backdrops": [{ "src": "icons/yarn-ball.svg", "tile": tile }] })), None)
        };
        assert_eq!(tile(json!(true)), Vec::<String>::new());
        assert_eq!(tile(json!("yes")), ["backdrops[0].tile must be true or false"]);
    }

    #[test]
    fn a_pack_may_carry_several_backdrops_images_and_videos() {
        let backdrops =
            json!(["icons/yarn-ball.svg", { "src": "icons/x.mp4", "loop": false, "then": "icons/yarn-ball.svg" }]);
        assert_eq!(validate(&with(json!({ "backdrops": backdrops })), None), Vec::<String>::new());
    }

    #[test]
    fn a_backdrop_has_to_be_an_image_or_a_video() {
        assert_eq!(
            validate(&with(json!({ "backdrops": ["sfx/act.wav"] })), Some(&skein())),
            ["backdrops[0].src: sfx/act.wav is not one of .svg .png .webp .gif .jpg .jpeg .mp4 .webm"]
        );
    }

    #[test]
    fn what_a_video_settles_on_has_to_be_a_still() {
        let backdrops = json!([{ "src": "icons/yarn-ball.svg", "then": "icons/x.mp4" }]);
        assert_eq!(
            validate(&with(json!({ "backdrops": backdrops })), None),
            ["backdrops[0].then: icons/x.mp4 is not one of .svg .png .webp .gif .jpg .jpeg"]
        );
    }

    #[test]
    fn the_old_single_backdrop_key_is_refused_with_a_pointer_to_the_new_one() {
        assert_eq!(
            validate(&with(json!({ "backdrop": "icons/yarn-ball.svg" })), Some(&skein())),
            ["backdrop is now a list: use backdrops"]
        );
    }

    #[test]
    fn a_pack_may_carry_several_music_tracks_with_titles() {
        let music = json!(["sfx/act.wav", { "src": "sfx/move.wav", "title": "Menu" }]);
        assert_eq!(validate(&with(json!({ "music": music })), Some(&skein())), Vec::<String>::new());
    }

    #[test]
    fn music_has_to_be_audio() {
        assert_eq!(
            validate(&with(json!({ "music": ["icons/yarn-ball.svg"] })), Some(&skein())),
            ["music[0].src: icons/yarn-ball.svg is not one of .wav .mp3 .ogg"]
        );
        // And has to be a list.
        assert_eq!(
            validate(&with(json!({ "music": "sfx/act.wav" })), Some(&skein())),
            ["music must be a list of tracks"]
        );
    }

    #[test]
    fn an_unknown_sound_slot_is_refused() {
        assert_eq!(
            validate(&with(json!({ "sfx": { "fanfare": "sfx/act.wav" } })), Some(&skein())),
            ["sfx.fanfare is not a known sound"]
        );
    }

    #[test]
    fn a_manifest_that_is_not_an_object_says_so() {
        assert_eq!(validate(&json!("skein"), None), ["theme.json is not an object"]);
        let empty = validate(&json!({}), None);
        assert_eq!(empty[0], "schema must be 1, got undefined");
        assert!(empty.contains(&"icons.todo is required".to_string()));
    }

    #[test]
    fn a_valid_pack_installs() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src").join("skein");
        copy_dir(&skein(), &src).unwrap();
        std::fs::write(src.join("theme.json"), with(json!({ "name": "My Skein" })).to_string()).unwrap();
        let user = tmp.path().join("user");
        let installed = install(&src, &user).unwrap();
        assert_eq!(installed.problems, Vec::<String>::new());
        assert_eq!(installed.dir, user.join("skein"));

        // And a user pack replaces the built-in one with its id.
        let packs = discover(&[builtin_dir(), user.clone()]);
        let ours = packs.iter().find(|p| p.id == "skein").unwrap();
        assert_eq!(ours.manifest.as_ref().unwrap()["name"], "My Skein");
        assert_eq!(ours.source, Some("user"));
        assert_eq!(packs.len(), 2);

        // A pack missing a file it names is not installed.
        std::fs::remove_file(src.join("icons").join("yarn-ball.svg")).unwrap();
        let user2 = tmp.path().join("user2");
        assert_eq!(install(&src, &user2).unwrap().problems, ["icons.todo: icons/yarn-ball.svg does not exist"]);
        // And nothing was copied.
        assert!(!user2.join("skein").exists());
    }
}
