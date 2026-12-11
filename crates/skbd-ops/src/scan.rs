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
    Ok(notes(&swept, &idle))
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
