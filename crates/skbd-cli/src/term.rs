//! `skbd term`: the daemon's terminals from an ordinary terminal. It lists
//! them, opens and closes them, and attaches to one the way the board's pane does.

use std::io::{Read, Write};
use std::time::Duration;

use anyhow::{Result, bail};
use skbd_config::config;
use skbd_daemon_client::daemon::{Client, Event, OpenTerm, Request, Sender, TermInfo, decode, encode};

use crate::sys;

/// The key that leaves an attached terminal running and returns to the shell: ctrl-\.
const DETACH: u8 = 0x1c;

pub const USAGE: &str = "usage: skbd term list [--json]
       skbd term open [<command>...]     start a command, or a login shell, in a new terminal
       skbd term attach <term>           show a terminal here. ctrl-\\ detaches and leaves it running
       skbd term close <term>            end a terminal's program and forget it";

pub fn run(args: &[String]) -> Result<()> {
    let store = config::store_dir();
    let named = |at: usize| match args.get(at) {
        Some(term) => Ok(term.clone()),
        None => bail!("{USAGE}"),
    };
    match args.first().map(String::as_str) {
        Some("list") => {
            let terms: Vec<TermInfo> = Client::connect_or_start(&store)?.request(&Request::List)?.field("terms")?;
            if args.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&terms)?);
                return Ok(());
            }
            for t in terms {
                let state = match t.exited {
                    Some(code) => format!("exited {code}"),
                    None => t.state.unwrap_or_else(|| "running".into()),
                };
                println!("{}  {}  {state}  {}", t.term, t.name, t.command);
            }
        }
        Some("open") => {
            let argv = args[1..].to_vec();
            let name = argv.first().cloned().unwrap_or_else(|| "shell".into());
            let cwd = std::env::current_dir().ok().map(|dir| dir.to_string_lossy().into_owned());
            let open = OpenTerm { name, cwd, argv, shell: true, ..OpenTerm::default() };
            let info: TermInfo = Client::connect_or_start(&store)?.request(&Request::Open(open))?.field("term")?;
            println!("{}", info.term);
        }
        Some("close") => {
            Client::connect_or_start(&store)?.request(&Request::Close { term: named(1)? })?;
        }
        Some("attach") => attach(&mut Client::connect_or_start(&store)?, &named(1)?)?,
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

fn fit(out: &mut Sender, term: &str, size: (u16, u16)) {
    let _ = out.send(&Request::Resize { term: term.to_string(), cols: size.0, rows: size.1 });
}

fn attach(client: &mut Client, term: &str) -> Result<()> {
    let reply = client.request(&Request::Attach { term: term.to_string() })?;
    let raw = sys::raw_mode();
    let mut screen = sys::screen();
    screen.write_all(&decode(&reply.field::<String>("replay")?))?;
    screen.flush()?;

    // The program is told this window's size, and again whenever it changes.
    let mut sizer = client.writer()?;
    let sized = term.to_string();
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let now = sys::size();
            if now != last
                && let Some(size) = now
            {
                fit(&mut sizer, &sized, size);
            }
            last = now;
            std::thread::sleep(Duration::from_millis(400));
        }
    });

    let mut keys = client.writer()?;
    let typed = term.to_string();
    let was = raw.saved();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut input = std::io::stdin();
        while let Ok(n) = input.read(&mut buf) {
            if n == 0 || buf[..n].contains(&DETACH) {
                break;
            }
            if keys.send(&Request::Write { term: typed.clone(), data: encode(&buf[..n]) }).is_err() {
                break;
            }
        }
        // The other thread is waiting on the daemon, so the leaving is done from here.
        was.restore();
        eprintln!("\r\n[detached from {typed}. It is still running]");
        std::process::exit(0);
    });

    while let Some(event) = client.next_event()? {
        match event {
            Event::Output { data, .. } => {
                screen.write_all(&decode(&data))?;
                screen.flush()?;
            }
            Event::Exit { code, .. } => {
                drop(raw);
                eprintln!("\r\n[{term} exited {code}]");
                return Ok(());
            }
            _ => {}
        }
    }
    Ok(())
}
