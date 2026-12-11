//! What a plugin may reach, decided from its manifest. Every host function
//! asks here first, and a plugin gets nothing its manifest did not name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use skbd_plugin_api::Permissions;

/// One plugin's permissions, with `~` resolved against a home directory.
#[derive(Clone, Debug)]
pub struct Grant {
    pub plugin: String,
    pub permissions: Permissions,
    pub home: PathBuf,
    /// The program the board's settings choose for a name a manifest lists.
    pub programs: BTreeMap<String, String>,
    /// Where a directory the manifest lists under `read` is, when the board's
    /// settings put it somewhere else.
    pub places: BTreeMap<String, PathBuf>,
    /// Environment variables a program this plugin runs does not get. They are
    /// the ones some plugin's manifest asks for and this one's does not, so
    /// running a program is no way around the `env` permission.
    pub withheld: Vec<String>,
}

impl Grant {
    /// The program to run for a name the plugin gave, or why it may not.
    /// Only a bare name the manifest lists is run, so a plugin cannot reach a
    /// program by its path. The board's settings may say which program that
    /// name stands for, and the plugin never sees or chooses it.
    pub fn program(&self, name: &str) -> Result<&str, String> {
        let listed = self.permissions.exec.iter().find(|allowed| allowed.as_str() == name);
        match listed {
            Some(allowed) if !name.is_empty() && !name.contains(['/', '\\']) => {
                Ok(self.programs.get(name).unwrap_or(allowed))
            }
            _ => Err(format!("{} may not run {name:?}: its manifest does not list it under exec", self.plugin)),
        }
    }

    /// A directory the manifest names, with a leading `~` as the home directory.
    pub fn root(&self, named: &str) -> PathBuf {
        for (listed, place) in &self.places {
            match named.strip_prefix(listed.as_str()) {
                Some("") => return place.clone(),
                Some(rest) if rest.starts_with(['/', '\\']) => return place.join(rest.trim_start_matches(['/', '\\'])),
                _ => {}
            }
        }
        match named.strip_prefix('~') {
            Some(rest) => self.home.join(rest.trim_start_matches(['/', '\\'])),
            None => PathBuf::from(named),
        }
    }

    /// The real path to read for one the plugin gave, or why it may not. The
    /// path is resolved first, so `..` and a link out of a listed directory
    /// do not get past the check.
    pub fn readable(&self, path: &str) -> Result<PathBuf, String> {
        let refused =
            || format!("{} may not read {path}: its manifest does not list a directory holding it", self.plugin);
        let real = std::fs::canonicalize(self.root(path)).map_err(|err| format!("{path}: {err}"))?;
        let held = |root: &String| std::fs::canonicalize(self.root(root)).is_ok_and(|root| real.starts_with(root));
        if self.permissions.read.iter().any(held) || self.writable(path).is_ok() { Ok(real) } else { Err(refused()) }
    }

    /// Where to write for a path the plugin gave, or why it may not. Only a
    /// file the manifest names whole is written.
    pub fn writable(&self, path: &str) -> Result<PathBuf, String> {
        let asked = self.root(path);
        let plain = !asked.components().any(|part| matches!(part, std::path::Component::ParentDir));
        let listed = self.permissions.write.iter().any(|listed| self.root(listed) == asked);
        if plain && listed {
            Ok(asked)
        } else {
            Err(format!("{} may not write {path}: its manifest does not list that file under write", self.plugin))
        }
    }

    /// The value of an environment variable the manifest lists, or nothing.
    pub fn env(&self, name: &str) -> Option<String> {
        self.permissions.env.iter().any(|allowed| allowed == name).then(|| std::env::var(name).ok()).flatten()
    }
}

/// Where a path is, for a message.
pub fn shown(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(home: &Path, permissions: Permissions) -> Grant {
        Grant {
            plugin: "p".into(),
            permissions,
            home: home.to_path_buf(),
            programs: BTreeMap::new(),
            places: BTreeMap::new(),
            withheld: Vec::new(),
        }
    }

    #[test]
    fn a_plugin_runs_only_the_programs_its_manifest_names() {
        let tmp = tempfile::tempdir().unwrap();
        let g = grant(tmp.path(), Permissions { exec: vec!["gh".into()], ..Permissions::default() });
        assert_eq!(g.program("gh"), Ok("gh"));
        assert!(g.program("git").unwrap_err().contains("may not run"));
        assert!(g.program("/usr/bin/gh").is_err(), "a path is not a name");
        assert!(g.program("").is_err());
    }

    #[test]
    fn a_plugin_reads_only_under_the_directories_its_manifest_names() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join("sessions/a")).unwrap();
        std::fs::create_dir_all(home.join("secret")).unwrap();
        std::fs::write(home.join("sessions/a/one.jsonl"), "{}").unwrap();
        std::fs::write(home.join("secret/key"), "k").unwrap();
        let g = grant(&home, Permissions { read: vec!["~/sessions".into()], ..Permissions::default() });

        assert!(g.readable("~/sessions/a/one.jsonl").is_ok());
        assert!(
            g.readable(&shown(&home.join("sessions/a/one.jsonl"))).is_ok(),
            "an absolute path under it is the same"
        );
        assert!(g.readable("~/secret/key").unwrap_err().contains("may not read"));
        assert!(g.readable("~/sessions/../secret/key").unwrap_err().contains("may not read"), "dots do not climb out");
        assert!(g.readable("~/sessions/a/missing").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(home.join("secret/key"), home.join("sessions/link")).unwrap();
            assert!(g.readable("~/sessions/link").unwrap_err().contains("may not read"), "a link does not lead out");
        }
    }

    #[test]
    fn a_plugin_sees_only_the_environment_its_manifest_names() {
        let tmp = tempfile::tempdir().unwrap();
        let g = grant(tmp.path(), Permissions { env: vec!["PATH".into()], ..Permissions::default() });
        assert!(g.env("PATH").is_some());
        assert_eq!(g.env("HOME"), None);
    }

    #[test]
    fn the_boards_settings_choose_the_program_behind_a_listed_name() {
        let tmp = tempfile::tempdir().unwrap();
        let listed = Permissions { exec: vec!["gh".into()], ..Permissions::default() };
        let mut grant = grant(tmp.path(), listed);
        assert_eq!(grant.program("gh"), Ok("gh"));
        grant.programs.insert("gh".into(), "/opt/tools/gh".into());
        grant.programs.insert("git".into(), "/usr/bin/git".into());
        assert_eq!(grant.program("gh"), Ok("/opt/tools/gh"), "the setting says which program a listed name runs");
        assert!(grant.program("git").is_err(), "a setting does not list a program the manifest left out");
        assert!(grant.program("/opt/tools/gh").is_err(), "the plugin still cannot name a path");
    }

    #[test]
    fn only_a_file_the_manifest_names_whole_is_written_and_it_can_be_read_back() {
        let tmp = std::env::temp_dir().join(format!("skbd-grant-write-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("agent")).unwrap();
        std::fs::write(tmp.join("agent/hooks.json"), "{}").unwrap();
        std::fs::write(tmp.join("agent/auth.json"), "{}").unwrap();
        let permissions = Permissions { write: vec!["~/agent/hooks.json".into()], ..Permissions::default() };
        let mut grant = grant(&tmp, permissions);

        assert_eq!(grant.writable("~/agent/hooks.json").unwrap(), tmp.join("agent/hooks.json"));
        assert!(grant.readable("~/agent/hooks.json").is_ok(), "what it may write it may read");
        assert!(grant.writable("~/agent/auth.json").is_err(), "a file beside it is not listed");
        assert!(grant.readable("~/agent/auth.json").is_err());
        assert!(grant.writable("~/agent/hooks.json/../auth.json").is_err());

        grant.places.insert("~/agent/hooks.json".into(), tmp.join("moved/hooks.json"));
        assert_eq!(grant.writable("~/agent/hooks.json").unwrap(), tmp.join("moved/hooks.json"));
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
