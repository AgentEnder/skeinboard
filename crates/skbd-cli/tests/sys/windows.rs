//! A PowerShell loop, `cmd` and `ping`, counted with PowerShell.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// Writes back each line it reads until its input ends. It has no quotes,
/// so `cmd` passes it on as it is.
const ECHO_LOOP: &str = "while($true){$l=[Console]::ReadLine();if($l -eq $null){break};[Console]::WriteLine($l)}";

/// A program that writes back each line it is sent, and its arguments.
pub const ECHO: (&str, &[&str]) = ("powershell", &["-NoProfile", "-Command", ECHO_LOOP]);

/// What ends a line typed into a terminal, and what ends its input.
pub const ENTER: &str = "\r";
pub const END_OF_INPUT: &str = "\u{1a}\r";

/// Whether a daemon that reloads is the same process afterwards.
pub const RELOAD_KEEPS_PID: bool = false;

/// What a terminal shows once `line` has been typed and echoed back.
pub fn echoed(line: &str) -> String {
    format!("{line}\r\n{line}")
}

fn cmd(script: &str) -> Vec<String> {
    ["cmd", "/c", script].map(String::from).to_vec()
}

/// Says whether it has the Linear token and what its GitHub token is, and stays.
pub fn says_its_tokens() -> Vec<String> {
    cmd("(if defined LINEAR_TOKEN (echo L=set) else (echo L=none G=%GH_TOKEN%)) & ping -n 30 127.0.0.1 >nul")
}

/// Echoes its input beside a child that sleeps for `nap` and outlives a
/// hangup, because `start` gives it a console of its own.
pub fn echo_beside_a_sleeper(nap: u32) -> Vec<String> {
    cmd(&format!("start ping -n {nap} 127.0.0.1 & powershell -NoProfile -Command {ECHO_LOOP}"))
}

/// How many sleepers for `nap` are running.
pub fn sleeping(nap: u32) -> usize {
    let script = format!(
        "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -like '*-n {nap} *' }}).Count"
    );
    let found = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8_lossy(&found.stdout).trim().parse().unwrap_or(0)
}

/// Copy a program to run.
pub fn copy(from: &Path, to: &Path) {
    std::fs::copy(from, to).unwrap();
}

/// Make a program look newly built. Opened for its attributes alone, which
/// Windows allows while somebody runs or reads the program.
pub fn stamp(bin: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    let program = std::fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).open(bin).unwrap();
    program.set_modified(SystemTime::now()).unwrap();
}

/// A program in `dir` that prints `says` whatever it is asked.
pub fn program_that_says(dir: &Path, says: &str) -> PathBuf {
    let at = dir.join("says.cmd");
    std::fs::write(&at, format!("@echo {says}\r\n")).unwrap();
    at
}
