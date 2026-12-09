//! The terminal host: one small process per store that owns every console
//! the daemon's terminals run on, with each terminal's process and job.
//!
//! A console ends with the process that made it, so a daemon that is
//! replaced by a newer build cannot own one. The host is only replaced by
//! ending its terminals, and so it keeps no names and decides nothing: the
//! command line, the environment and the console's flags all come from the daemon.

pub mod protocol;
pub mod ring;
pub mod sys;
