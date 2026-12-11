//! What other people said on the refs a task holds.

use std::collections::HashMap;

use anyhow::Result;
use skbd_plugin_api::Heard;

use super::Env;
use super::gh::first_line;
use skbd_store::model::{Front, Ref};
use skbd_store::store::feedback_sources;

/// A ref whose feedback is read again, and the `updatedAt` it is read at.
struct Wanted {
    r: Ref,
    stamp: Option<String>,
}

/// Save what was said on the refs that can hold feedback for these tasks.
///
/// A ref is read again only when its `updatedAt` moved since it was last read,
/// so a quiet board costs no extra call. `fresh` maps a ref to the `updatedAt`
/// this scan saw, which the stored record does not always carry. A failure
/// comes back as a note. It leaves the last answer in place and costs the scan
/// nothing else.
pub fn refresh_feedback(
    env: &Env,
    fronts: &[&Front],
    fresh: &HashMap<String, Option<String>>,
    skip: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut want: Vec<(String, Wanted)> = Vec::new();
    for front in fronts {
        for r in feedback_sources(front) {
            let key = r.r#ref.to_lowercase();
            let stamp = fresh.get(&key).cloned().flatten().or_else(|| r.updated_at.clone());
            if env.store.read_feedback(&r.r#ref).is_some_and(|had| had.stamp == stamp) {
                continue;
            }
            let wanted = Wanted { r: r.clone(), stamp };
            match want.iter_mut().find(|(had, _)| *had == key) {
                Some((_, had)) => *had = wanted,
                None => want.push((key, wanted)),
            }
        }
    }

    let mut notes = Vec::new();
    let items = |batch: &[&Wanted]| batch.iter().map(|w| w.r.clone()).collect::<Vec<Ref>>();
    // Each provider is asked about its own items.
    let mut loaded = env.plugins.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for plugin in loaded.iter_mut() {
        let name = plugin.manifest().name.clone();
        let Some(prefix) = plugin.manifest().ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase())) else {
            continue;
        };
        if skip(&name) {
            continue;
        }
        let own: Vec<&Wanted> =
            want.iter().map(|(key, w)| (key, w)).filter(|(key, _)| key.starts_with(&prefix)).map(|(_, w)| w).collect();
        for batch in own.chunks(20) {
            let heard = plugin.heard(&items(batch)).and_then(|heard| keep(env, batch, heard, &mut notes));
            if let Err(err) = heard {
                notes.push(format!("{name} comments not read: {}", first_line(&format!("{err:#}"))));
            }
        }
    }
    notes
}

/// Keep what a provider heard, each item under the stamp it was asked at.
fn keep(env: &Env, batch: &[&Wanted], heard: Heard, notes: &mut Vec<String>) -> Result<()> {
    notes.extend(heard.notes);
    for w in batch {
        if let Some(said) = heard.said.get(&w.r.r#ref) {
            env.store.write_feedback(&w.r.r#ref, w.stamp.as_deref(), said)?;
        }
        if let (Some(text), Some(key)) = (heard.texts.get(&w.r.r#ref), skbd_store::refs::text_key(&w.r.r#ref)) {
            env.store.write_ticket_comments(&key, text)?;
        }
    }
    Ok(())
}
