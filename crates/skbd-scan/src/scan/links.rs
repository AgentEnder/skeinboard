//! Links between the items of different providers, which only the board can
//! see. A provider reports the links its own system records. This reads one
//! provider's text for ids another provider says are its own.
//!
//! An id in text is only a candidate. A regular expression matches things
//! that are not items, and a wrong link fuses two unrelated jobs into one
//! task, so the board asks the owning provider for each candidate and links
//! only the ones it answers for.

use std::collections::BTreeMap;

use regex::Regex;
use skbd_plugin_api::Manifest;

/// The provider a ref belongs to, as the part before its colon.
fn provider_of(r: &str) -> &str {
    r.split_once(':').map_or("", |(prefix, _)| prefix)
}

/// The ref a person means by what they typed: a whole ref under a
/// provider's prefix, or an id written the way one of its patterns finds.
pub fn named(typed: &str, manifests: &[Manifest]) -> Option<String> {
    for ids in manifests.iter().filter_map(|manifest| manifest.ids.as_ref()) {
        if let Some((prefix, id)) = typed.split_once(':')
            && prefix.eq_ignore_ascii_case(&ids.prefix)
            && !id.is_empty()
        {
            return Some(format!("{}:{id}", ids.prefix));
        }
    }
    written(typed, manifests).map(|(named, _)| named)
}

/// The ref an id or a link stands for when one of a provider's patterns
/// takes all of it, with whether it is a `pr` or an `issue`.
pub fn written(typed: &str, manifests: &[Manifest]) -> Option<(String, &'static str)> {
    for ids in manifests.iter().filter_map(|manifest| manifest.ids.as_ref()) {
        for written in &ids.written {
            let Ok(find) = Regex::new(&written.find) else { continue };
            let Some(found) = find.captures(typed).filter(|found| found[0].len() == typed.len()) else { continue };
            let mut id = String::new();
            if written.id.is_empty() {
                id.push_str(&found[0]);
            } else {
                found.expand(&written.id, &mut id);
            }
            let kind = if written.kind == "pr" { "pr" } else { "issue" };
            return Some((format!("{}:{id}", ids.prefix), kind));
        }
    }
    None
}

/// Pairs of an item and a ref its text names that belongs to another
/// provider. `texts` is each item's own text by its ref.
pub fn candidates(texts: &BTreeMap<String, String>, manifests: &[&Manifest]) -> Vec<(String, String)> {
    let mut finders: Vec<(&str, Regex, &str)> = Vec::new();
    for ids in manifests.iter().filter_map(|manifest| manifest.ids.as_ref()) {
        // A pattern that does not compile finds nothing. Loading the plugin reports it.
        let compiled =
            ids.written.iter().filter_map(|w| Some((ids.prefix.as_str(), Regex::new(&w.find).ok()?, w.id.as_str())));
        finders.extend(compiled);
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (from, text) in texts {
        for (prefix, find, id) in &finders {
            if provider_of(from).eq_ignore_ascii_case(prefix) {
                continue;
            }
            for found in find.captures_iter(text) {
                let mut named = String::new();
                if id.is_empty() {
                    named.push_str(&found[0]);
                } else {
                    found.expand(id, &mut named);
                }
                let pair = (from.clone(), format!("{prefix}:{named}"));
                if !out.contains(&pair) {
                    out.push(pair);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_in_another_providers_text_is_a_candidate_link() {
        let texts: BTreeMap<String, String> = [
            ("github:o/r#7", "Fixes NXC-4829, and see https://github.com/o/r/pull/5 and o/r#6. NXC-4829 again."),
            ("linear:NXC-1", "Tracked in https://github.com/nrwl/nx/pull/38315 and nrwl/ocean#16674, after NXC-2."),
        ]
        .into_iter()
        .map(|(r, text)| (r.to_string(), text.to_string()))
        .collect();
        let linear = skbd_plugin_linear::manifest();
        let github = skbd_plugin_github::manifest();
        let found = candidates(&texts, &[&github, &linear]);

        let tracker = Manifest {
            ids: Some(skbd_plugin_api::Ids {
                prefix: "tracker".into(),
                written: vec![skbd_plugin_api::Written { find: r"\bTR-\d+\b".into(), ..Default::default() }],
                ..Default::default()
            }),
            ..Manifest::default()
        };
        let known = [tracker];
        assert_eq!(named("TR-7", &known).as_deref(), Some("tracker:TR-7"), "an id as its provider writes it");
        assert_eq!(named("Tracker:TR-7", &known).as_deref(), Some("tracker:TR-7"), "a whole ref");
        assert_eq!(named("see TR-7", &known), None, "the pattern has to take all of it");
        assert_eq!(named("t-fix-the-gate", &known), None);
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        // A provider's own ids in its own text are its own business, and a repeat is one link.
        assert_eq!(
            found,
            [
                pair("github:o/r#7", "linear:NXC-4829"),
                pair("linear:NXC-1", "github:nrwl/ocean#16674"),
                pair("linear:NXC-1", "github:nrwl/nx#38315"),
            ]
        );
    }
}
