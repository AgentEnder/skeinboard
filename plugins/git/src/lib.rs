//! Skeinboard's git plugin: a `pre-push` hook in git's global config that tells the board of a push.
//!
//! Git runs a hook named in its config from 2.54 on. An older git skips it
//! and says nothing, so putting the hook in checks every git on `PATH`.

use skbd_plugin_api::hook::{Event, Happened, Hooked, Pushed};

/// The name the hook goes by in git's config.
const NAME: &str = "hook.skeinboard";
/// The first git that runs a hook named in its config.
const NEEDS: (u32, u32) = (2, 54);
/// Where the hook is kept, as a person is told it.
const WHERE: &str = "your global git config";

/// The major and minor version in what `git --version` prints.
fn version_of(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split_whitespace().nth(2)?.split('.').map(str::parse::<u32>);
    Some((parts.next()?.ok()?, parts.next()?.ok()?))
}

/// One git on `PATH`, with what it says its version is.
#[derive(Debug, Clone, PartialEq)]
pub struct Git {
    pub path: String,
    pub says: String,
}

impl Git {
    fn runs_the_hook(&self) -> bool {
        version_of(&self.says).is_some_and(|found| found >= NEEDS)
    }

    /// Its version number alone, such as `2.50.1`.
    fn version(&self) -> Option<&str> {
        self.says.split_whitespace().nth(2)
    }

    /// The directory it is in.
    fn dir(&self) -> &str {
        self.path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir)
    }
}

/// Why the hook cannot be put in with these gits on `PATH`, and what to do about it.
/// `None` when the first of them runs it.
fn too_old(gits: &[Git], macos: bool) -> Option<String> {
    let needs = format!("The push hook needs git {}.{} or newer", NEEDS.0, NEEDS.1);
    let again = "run `skbd hooks git` again";
    let Some(first) = gits.first() else {
        return Some(format!("{needs}, and no git is on your PATH."));
    };
    if first.runs_the_hook() {
        return None;
    }
    let found = match first.version() {
        Some(version) => format!("{} is {version}", first.path),
        None => format!("{} did not report a version", first.path),
    };
    let fix = match gits.iter().find(|git| git.runs_the_hook()) {
        Some(newer) => format!(
            "{} is {}. Put {} before {} in your PATH and {again}.",
            newer.path,
            newer.version().unwrap_or_default(),
            newer.dir(),
            first.dir()
        ),
        None if macos => format!("Update git with `brew install git` and {again}."),
        None => format!("Update git and {again}."),
    };
    Some(format!("{needs}, and {found}.\n{fix}"))
}

/// The gits further along `PATH` that skip the hook, for a reader whose tools run one of them by its path.
fn skipped_by(gits: &[Git]) -> Vec<String> {
    let note = |git: &Git| {
        let version = git.version().map(|version| format!(" is {version}, which")).unwrap_or_default();
        format!("{}{version} is too old to run the hook. The board won't see a push made with it.", git.path)
    };
    gits.iter().skip(1).filter(|git| !git.runs_the_hook()).map(note).collect()
}

/// What git is told to run. A skbd that has gone, or that fails, must not stop a push.
fn line(command: &str) -> String {
    format!("{command} \"$@\" || true")
}

/// The branches on a `pre-push` hook's input, where each line reads
/// `<local ref> <local sha> <remote ref> <remote sha>`.
fn branches_of(input: &str) -> Vec<String> {
    let branch = |line: &str| line.split_whitespace().nth(2)?.strip_prefix("refs/heads/").map(str::to_string);
    input.lines().filter_map(branch).collect()
}

/// What a run of the hook means. Git gives `pre-push` the remote's name and its URL.
pub fn happened(event: &Event) -> Option<Happened> {
    let branches = branches_of(&event.input);
    let url = event.args.get(1).filter(|_| !branches.is_empty())?.clone();
    Some(Happened::Pushed(Pushed { url, branches, after: Some("git".to_string()) }))
}

/// Git as the plugin reaches it, so the tests can stand in for it.
pub trait Machine {
    /// Whether `git` ended well with these arguments, and what it printed.
    fn git(&self, args: &[&str]) -> Result<(bool, String), String>;
    /// Every git on `PATH`, first found first.
    fn gits(&self) -> Result<Vec<Git>, String>;
    fn macos(&self) -> bool;
}

/// Name the hook in git's global config so that it runs `command`, or take it out.
pub fn set(machine: &impl Machine, command: Option<&str>) -> Result<Hooked, String> {
    let (command_key, event_key) = (format!("{NAME}.command"), format!("{NAME}.event"));
    let had = machine.git(&["config", "--global", "--get-all", &command_key])?.1;
    let done = |changed: bool, notes: Vec<String>| Hooked { file: WHERE.to_string(), changed, problem: None, notes };
    let Some(command) = command else {
        if !had.is_empty() {
            machine.git(&["config", "--global", "--remove-section", NAME])?;
        }
        return Ok(done(!had.is_empty(), Vec::new()));
    };
    let gits = machine.gits()?;
    if let Some(why) = too_old(&gits, machine.macos()) {
        return Err(why);
    }
    let wanted = line(command);
    let events = machine.git(&["config", "--global", "--get-all", &event_key])?.1;
    if had == wanted && events == "pre-push" {
        return Ok(done(false, skipped_by(&gits)));
    }
    for (key, value) in [(&command_key, wanted.as_str()), (&event_key, "pre-push")] {
        if !machine.git(&["config", "--global", "--replace-all", key, value])?.0 {
            return Err(format!("git would not set {key}."));
        }
    }
    let mut notes = vec!["The board now refetches a task as soon as its branch is pushed.".to_string()];
    notes.extend(skipped_by(&gits));
    Ok(done(true, notes))
}

#[cfg(target_arch = "wasm32")]
mod exported {
    use extism_pdk::{FnResult, Json, plugin_fn};
    use skbd_plugin_sdk::serde::Deserialize;

    use super::*;

    struct Board;

    impl Machine for Board {
        fn git(&self, args: &[&str]) -> Result<(bool, String), String> {
            let ran = skbd_plugin_sdk::exec("git", args).map_err(|err| format!("git did not run: {err}"))?;
            Ok((ran.ok, ran.stdout.trim().to_string()))
        }

        fn gits(&self) -> Result<Vec<Git>, String> {
            let found = skbd_plugin_sdk::exec_each("git", &["--version"]).map_err(|err| err.to_string())?;
            Ok(found.into_iter().map(|git| Git { path: git.path, says: git.stdout.trim().to_string() }).collect())
        }

        fn macos(&self) -> bool {
            // The plugin is built for no system, so Apple's own git is the sign of a Mac.
            self.gits().is_ok_and(|gits| gits.iter().any(|git| git.says.contains("Apple Git")))
        }
    }

    #[derive(Deserialize)]
    #[serde(crate = "skbd_plugin_sdk::serde")]
    pub struct Hook {
        command: Option<String>,
    }

    #[plugin_fn]
    pub fn set_hooks(Json(asked): Json<Hook>) -> FnResult<Json<Option<Hooked>>> {
        let hooked = set(&Board, asked.command.as_deref()).unwrap_or_else(|problem| Hooked {
            file: WHERE.to_string(),
            problem: Some(problem),
            ..Hooked::default()
        });
        Ok(Json(Some(hooked)))
    }

    #[plugin_fn]
    pub fn hook_event(Json(event): Json<Event>) -> FnResult<Json<Option<Happened>>> {
        Ok(Json(happened(&event)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn git(path: &str, says: &str) -> Git {
        Git { path: path.into(), says: says.into() }
    }

    #[test]
    fn a_git_version_is_read_from_what_git_prints() {
        assert_eq!(version_of("git version 2.56.1"), Some((2, 56)));
        assert_eq!(version_of("git version 2.50.1 (Apple Git-155)"), Some((2, 50)));
        assert!(version_of("git version 2.44.0").is_some_and(|found| found < NEEDS));
        assert_eq!(version_of("nonsense"), None);
    }

    #[test]
    fn a_git_too_old_for_the_hook_is_named_with_what_to_do_about_it() {
        let apple = git("/usr/bin/git", "git version 2.50.1 (Apple Git-155)");
        let brew = git("/opt/homebrew/bin/git", "git version 2.56.1");

        assert_eq!(too_old(&[brew.clone(), apple.clone()], true), None);
        assert_eq!(
            skipped_by(&[brew.clone(), apple.clone()]),
            ["/usr/bin/git is 2.50.1, which is too old to run the hook. The board won't see a push made with it."]
        );
        assert!(skipped_by(std::slice::from_ref(&brew)).is_empty());

        // A newer git further along PATH is pointed at, since no update is needed.
        assert_eq!(
            too_old(&[apple.clone(), brew], true).unwrap(),
            "The push hook needs git 2.54 or newer, and /usr/bin/git is 2.50.1.\n\
             /opt/homebrew/bin/git is 2.56.1. Put /opt/homebrew/bin before /usr/bin in your PATH \
             and run `skbd hooks git` again."
        );
        let alone = too_old(std::slice::from_ref(&apple), true).unwrap();
        assert!(alone.ends_with("\nUpdate git with `brew install git` and run `skbd hooks git` again."), "{alone}");
        assert!(too_old(&[apple], false).unwrap().ends_with("\nUpdate git and run `skbd hooks git` again."));
        assert!(too_old(&[git("/bin/git", "")], false).unwrap().contains("and /bin/git did not report a version."));
        assert_eq!(too_old(&[], false).unwrap(), "The push hook needs git 2.54 or newer, and no git is on your PATH.");
    }

    #[test]
    fn a_push_is_read_from_what_git_gives_the_hook() {
        let input = "refs/heads/a 1 refs/heads/fix-it 0\nrefs/tags/v1 1 refs/tags/v1 0\nHEAD 1 refs/heads/old 2\n";
        let event = Event { args: vec!["origin".into(), "git@github.com:o/r.git".into()], input: input.into() };
        let pushed = Pushed {
            url: "git@github.com:o/r.git".into(),
            branches: vec!["fix-it".into(), "old".into()],
            after: Some("git".into()),
        };
        assert_eq!(happened(&event), Some(Happened::Pushed(pushed)));

        // A push of tags alone, or a run with no remote, concerns no task.
        assert_eq!(happened(&Event { input: "a 1 refs/tags/v1 0\n".into(), ..event.clone() }), None);
        assert_eq!(happened(&Event { args: Vec::new(), ..event }), None);
    }

    /// A git that keeps its global config in memory.
    struct Fake {
        gits: Vec<Git>,
        config: RefCell<Vec<(String, String)>>,
    }

    impl Machine for Fake {
        fn git(&self, args: &[&str]) -> Result<(bool, String), String> {
            let mut config = self.config.borrow_mut();
            match args {
                ["config", "--global", "--get-all", key] => {
                    let held = config.iter().find(|(held, _)| held == key).map(|(_, value)| value.clone());
                    Ok((held.is_some(), held.unwrap_or_default()))
                }
                ["config", "--global", "--replace-all", key, value] => {
                    config.retain(|(held, _)| held != key);
                    config.push((key.to_string(), value.to_string()));
                    Ok((true, String::new()))
                }
                ["config", "--global", "--remove-section", section] => {
                    config.retain(|(held, _)| !held.starts_with(section));
                    Ok((true, String::new()))
                }
                other => Err(format!("an unexpected git {other:?}")),
            }
        }

        fn gits(&self) -> Result<Vec<Git>, String> {
            Ok(self.gits.clone())
        }

        fn macos(&self) -> bool {
            false
        }
    }

    #[test]
    fn the_hook_goes_into_gits_global_config_and_comes_out_again() {
        let brew = git("/opt/homebrew/bin/git", "git version 2.56.1");
        let apple = git("/usr/bin/git", "git version 2.50.1 (Apple Git-155)");
        let fake = Fake { gits: vec![brew, apple], config: RefCell::default() };
        let command = "\"/opt/my apps/skbd\" hook git";

        let added = set(&fake, Some(command)).unwrap();
        assert!(added.changed && added.file == "your global git config");
        assert_eq!(added.notes.len(), 2, "what it does, and the older git that skips it: {:?}", added.notes);
        // The hook passes on what git tells it and cannot fail a push.
        let held = fake.config.borrow().clone();
        assert_eq!(
            held,
            [
                ("hook.skeinboard.command".to_string(), "\"/opt/my apps/skbd\" hook git \"$@\" || true".to_string()),
                ("hook.skeinboard.event".to_string(), "pre-push".to_string()),
            ]
        );

        let again = set(&fake, Some(command)).unwrap();
        assert!(!again.changed && again.notes.len() == 1, "{:?}", again.notes);
        assert!(set(&fake, None).unwrap().changed && fake.config.borrow().is_empty());
        assert!(!set(&fake, None).unwrap().changed);

        // A git too old to run the hook is told of, and nothing is written.
        let old = Fake { gits: vec![git("/usr/bin/git", "git version 2.44.0")], config: RefCell::default() };
        assert!(set(&old, Some(command)).unwrap_err().starts_with("The push hook needs git 2.54 or newer"));
        assert!(old.config.borrow().is_empty());
    }
}
