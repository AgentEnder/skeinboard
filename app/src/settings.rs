//! What the board remembers between launches: the pinned theme, the mute
//! switch, the filters. One small JSON file beside the store.

use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Default)]
pub struct Settings {
    file: Option<PathBuf>,
    values: BTreeMap<String, String>,
}

impl Settings {
    pub fn load(file: PathBuf) -> Self {
        let values =
            std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        Self { file: Some(file), values }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Every setting whose key starts with `prefix`.
    pub fn starting_with<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.values.iter().filter(move |(key, _)| key.starts_with(prefix)).map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn is(&self, key: &str, value: &str) -> bool {
        self.get(key) == Some(value)
    }

    /// `None` forgets the key. A write that fails is not worth failing over:
    /// the setting simply does not survive the next launch.
    pub fn set(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(v) => self.values.insert(key.to_string(), v.to_string()),
            None => self.values.remove(key),
        };
        if let (Some(file), Ok(json)) = (&self.file, serde_json::to_string_pretty(&self.values)) {
            let _ = std::fs::write(file, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_survives_a_reload_and_can_be_forgotten() {
        let file = std::env::temp_dir().join(format!("skeinboard-settings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut s = Settings::load(file.clone());
        assert_eq!(s.get("muted"), None);
        s.set("muted", Some("1"));
        s.set("lane", Some("mine"));
        let mut again = Settings::load(file.clone());
        assert!(again.is("muted", "1") && again.is("lane", "mine"));
        again.set("muted", None);
        assert_eq!(Settings::load(file.clone()).get("muted"), None);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_broken_file_reads_as_empty() {
        let file = std::env::temp_dir().join(format!("skeinboard-broken-{}.json", std::process::id()));
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(Settings::load(file.clone()).get("x"), None);
        let _ = std::fs::remove_file(&file);
    }
}
