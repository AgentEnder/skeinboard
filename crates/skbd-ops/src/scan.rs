//! The sweep of GitHub and Linear, with the multiplexer wired in so that a
//! sweep closes the agents whose work has finished.

use anyhow::Result;
use skbd_agents::mux::{Registry, Swept};
use skbd_scan::scan::{self, Env, Hooks, Outcome};
use skbd_store::store::Store;

/// The notes a sweep prints about the agents it closed or kept.
fn notes(swept: &[Swept], idle: &[Swept]) -> Vec<String> {
    let mut lines = Vec::new();
    let finished = swept.iter().filter(|s| s.closed).count();
    if finished > 0 {
        lines.push(format!("closed {finished} finished agent(s)"));
    }
    let closed: Vec<&str> = idle.iter().filter(|s| s.closed).map(|s| s.id.as_str()).collect();
    if !closed.is_empty() {
        lines.push(format!("closed {} idle agent(s): {}", closed.len(), closed.join(", ")));
    }
    for kept in swept.iter().filter(|s| s.why == "its agent is still working") {
        lines.push(format!("agent kept for {}: {}", kept.id, kept.why));
    }
    lines
}

fn sweep_agents(store: &Store) -> Result<Vec<String>> {
    let registry = Registry::at(store.clone());
    let swept = registry.sweep(false)?;
    let mut idle = registry.sweep_idle(false, None)?;
    idle.extend(registry.sweep_extras(false, None)?);
    let mut lines = notes(&swept, &idle);
    lines.extend(tell_behind(store, &registry));
    Ok(lines)
}

/// What an agent is told when its worktree lacks commits its PR holds.
fn behind_brief(pr: &str) -> String {
    let pr = pr.split_once(':').map_or(pr, |(_, name)| name);
    format!(
        "The branch of {pr} has commits on GitHub that this worktree lacks. Fetch them and integrate them before you \
         do anything else: `git pull --rebase` when your local commits are not pushed, and a plain `git pull` \
         otherwise. Read what came in, because it may change what you were about to do. Do not force-push over those \
         commits."
    )
}

/// Tell each live agent whose worktree has fallen behind its PR to take the
/// new commits in. An agent is told once for each commit that arrives.
fn tell_behind(store: &Store, registry: &Registry) -> Vec<String> {
    let file = store.dir.join("cache").join("behind-told.json");
    let mut told: std::collections::BTreeMap<String, String> =
        std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let behind = skbd_board::board::behind(store);
    let live = registry.live();
    let mut lines = Vec::new();
    let before = told.clone();
    told.retain(|task, _| behind.iter().any(|(rec, _, _)| &rec.id == task));
    for (rec, pr, at) in &behind {
        if told.get(&rec.id) == Some(at) {
            continue;
        }
        let Some(front) = rec.front.as_ref() else { continue };
        let statuses = registry.statuses(front, &live);
        // A blocked agent waits on a question, and a paste would answer it.
        let lead = skbd_agents::mux::acting_lead(&statuses).filter(|at| statuses[*at].as_deref() != Some("blocked"));
        let Some(block) = lead.and_then(|at| front.agents[at].mux.as_ref()) else { continue };
        match registry.send(block, &behind_brief(pr)) {
            Ok(()) => {
                told.insert(rec.id.clone(), at.clone());
                lines.push(format!("told {}'s agent its worktree is behind its PR", rec.id));
            }
            Err(err) => {
                lines.push(format!("{}: its worktree is behind its PR, and its agent was not told: {err}", rec.id))
            }
        }
    }
    if told != before {
        let _ = std::fs::create_dir_all(store.dir.join("cache"));
        let _ = std::fs::write(&file, serde_json::to_string(&told).unwrap_or_default());
    }
    lines
}

/// Run a scan of one store with the arguments `skbd scan` takes, and hand back what it said.
pub fn run_quietly(store: &Store, args: &[String]) -> Outcome {
    let hooks = Hooks {
        sweep_agents: Box::new(|store| {
            sweep_agents(store).unwrap_or_else(|err| vec![format!("agent cleanup skipped: {err:#}")])
        }),
        plans: Box::new(skbd_agents::agents::plans),
    };
    scan::run_in(&Env { store: store.clone(), ..Env::from_config(hooks) }, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swept(id: &str, closed: bool, why: &str) -> Swept {
        Swept { id: id.into(), at: "x".into(), closed, idle: false, why: why.into() }
    }

    #[test]
    fn a_sweep_says_what_it_closed_and_what_it_kept() {
        let finished = [swept("t-1", true, "merged"), swept("t-2", false, "its agent is still working")];
        let idle = [swept("t-3", true, "idle"), swept("t-4", true, "idle"), swept("t-5", false, "busy")];
        assert_eq!(
            notes(&finished, &idle),
            [
                "closed 1 finished agent(s)",
                "closed 2 idle agent(s): t-3, t-4",
                "agent kept for t-2: its agent is still working"
            ]
        );
        assert!(notes(&[], &[]).is_empty());
    }
}
