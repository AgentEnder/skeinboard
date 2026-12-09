//! The processes a terminal started, found in the process table, and how
//! they are ended when the terminal is closed.
//!
//! A terminal's process leads a session of its own. What it starts stays in
//! that session unless it takes one of its own, and stays its descendant
//! unless its parent ends first. Either tie finds it. A process that cut
//! both is out of reach here.

use std::collections::HashSet;
use std::time::{Duration, Instant};

/// One running process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// The session it is in, which is the pid of the process that leads it.
    pub sid: i32,
    /// When it started, in the system's own units. With the pid this names
    /// one process for good, where a pid alone is handed out again.
    pub started: u64,
}

/// A process named so that another with its pid is not mistaken for it.
pub type Named = (i32, u64);

impl Proc {
    pub fn named(&self) -> Named {
        (self.pid, self.started)
    }
}

/// Every process this user can see.
#[cfg(target_os = "macos")]
pub fn list() -> Vec<Proc> {
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize;
    // Processes start while this runs, so there is room for some more.
    let mut pids = vec![0i32; count + 64];
    let bytes = (pids.len() * size_of::<i32>()) as libc::c_int;
    // SAFETY: `pids` is valid for `bytes` bytes.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) }.max(0) as usize;
    pids.truncate(filled);
    let one = |pid: i32| {
        // SAFETY: an all-zero `proc_bsdinfo` is a valid one, being plain numbers.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: `info` is valid for `size` bytes.
        let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
        // SAFETY: `getsid` takes no pointers.
        let sid = unsafe { libc::getsid(pid) };
        (read == size).then(|| Proc {
            pid,
            ppid: info.pbi_ppid as i32,
            sid,
            started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        })
    };
    pids.into_iter().filter(|pid| *pid > 0).filter_map(one).collect()
}

/// Every process this user can see.
#[cfg(target_os = "linux")]
pub fn list() -> Vec<Proc> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    let one = |pid: i32| {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name is in brackets and may hold spaces or brackets of its own.
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let number = |at: usize| fields.get(at)?.parse::<u64>().ok();
        // After the name: state, ppid, pgrp, session, and starttime as the twentieth.
        Some(Proc { pid, ppid: number(1)? as i32, sid: number(3)? as i32, started: number(19)? })
    };
    entries.flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).filter_map(one).collect()
}

/// Every process this user can see. Nothing here knows how to list them on this system.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn list() -> Vec<Proc> {
    Vec::new()
}

/// `root` and everything tied to it among `all`: what is in the session it
/// leads, and what descends from any of those.
pub fn tree_of(root: i32, all: &[Proc]) -> Vec<Proc> {
    let mut held: HashSet<i32> = all.iter().filter(|p| p.pid == root || p.sid == root).map(|p| p.pid).collect();
    loop {
        let more: Vec<i32> =
            all.iter().filter(|p| held.contains(&p.ppid) && !held.contains(&p.pid)).map(|p| p.pid).collect();
        if more.is_empty() {
            break;
        }
        held.extend(more);
    }
    all.iter().filter(|p| held.contains(&p.pid)).copied().collect()
}

fn signal(pid: i32, signal: i32) {
    // Pid 1 and below mean a whole group or everything, and are never one of ours.
    if pid > 1 && pid != std::process::id() as i32 {
        // SAFETY: `kill` takes no pointers.
        unsafe { libc::kill(pid, signal) };
    }
}

/// Whichever of `named` are still running, with everything they have started since.
fn still(named: &HashSet<Named>) -> Vec<Proc> {
    let all = list();
    let mut left: Vec<Proc> = Vec::new();
    for root in all.iter().filter(|p| named.contains(&p.named())) {
        for found in tree_of(root.pid, &all) {
            if !left.contains(&found) {
                left.push(found);
            }
        }
    }
    left
}

/// End the named processes and whatever they start meanwhile. Each is hung
/// up on first, as a closing terminal does, and anything still running after
/// `grace` is ended outright.
pub fn end(named: Vec<Named>, grace: Duration) {
    let mut named: HashSet<Named> = named.into_iter().collect();
    for running in still(&named) {
        named.insert(running.named());
        signal(running.pid, libc::SIGHUP);
        // One that is stopped takes nothing until it is told to carry on.
        signal(running.pid, libc::SIGCONT);
    }
    let begun = Instant::now();
    loop {
        let left = still(&named);
        if left.is_empty() {
            return;
        }
        named.extend(left.iter().map(Proc::named));
        if begun.elapsed() >= grace {
            left.iter().for_each(|running| signal(running.pid, libc::SIGKILL));
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pid: i32, ppid: i32, sid: i32) -> Proc {
        Proc { pid, ppid, sid, started: pid as u64 }
    }

    #[test]
    fn a_tree_is_the_session_and_everything_descended_from_it() {
        let all = [
            at(10, 1, 10),
            // A child, and a grandchild that took a session of its own.
            at(11, 10, 10),
            at(12, 11, 12),
            at(13, 12, 12),
            // Left in the session after its parent ended.
            at(14, 1, 10),
            // Somebody else's.
            at(20, 1, 20),
            at(21, 20, 20),
        ];
        let pids = |root| tree_of(root, &all).iter().map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(pids(10), [10, 11, 12, 13, 14]);
        assert_eq!(pids(20), [20, 21]);
        assert!(pids(99).is_empty());
    }

    #[test]
    fn this_process_is_in_the_table_under_its_parent() {
        let me = std::process::id() as i32;
        let found = list().into_iter().find(|p| p.pid == me).expect("this process is listed");
        // SAFETY: `getppid` takes nothing and cannot fail.
        assert_eq!(found.ppid, unsafe { libc::getppid() });
        assert!(found.started > 0);
    }
}
