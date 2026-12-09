//! rexnb: session notes for the Rex terminal.
//!
//! ```text
//! rexnb open   --session ID [--label L] [--short ID] [--cwd DIR] [--dir DIR] [--editor CMD]
//!              [--open-in rexnb|editor] [--theme dark|light] [--mouse] [--utc-offset SECS]
//! rexnb add    --session ID --text TEXT [--dir DIR] [--utc-offset SECS]
//! rexnb path   --session ID [--dir DIR]
//! rexnb pane   --session ID [--dir DIR]
//! rexnb edit   --session ID --token T --run CMD [--dir DIR] [--utc-offset SECS]
//! ```
//!
//! `open` is the note pane Rex starts, and `edit` runs your editor in a pane
//! of its own for it (⌃O); the rest are small, fast commands the Lua side
//! runs. They print JSON on success and a message on stderr, with
//! status 1, on failure.

mod app;
mod editor;
mod note;
mod store;
mod view;

use std::collections::HashMap;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde_json::json;
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use store::Store;

const USAGE: &str = "usage: rexnb open|add|path|pane|edit [--flags]  (see the README)";

struct Args {
    cmd: String,
    flags: HashMap<String, String>,
}

impl Args {
    fn parse() -> Result<Args, String> {
        let mut it = std::env::args().skip(1);
        let cmd = it.next().ok_or(USAGE)?;
        let mut flags = HashMap::new();
        while let Some(arg) = it.next() {
            let name = arg.strip_prefix("--").ok_or_else(|| format!("unexpected argument {arg:?}"))?;
            if let Some((k, v)) = name.split_once('=') {
                flags.insert(k.to_string(), v.to_string());
            } else if name == "mouse" {
                flags.insert(name.to_string(), "true".into());
            } else {
                let value = it.next().ok_or_else(|| format!("--{name} needs a value"))?;
                flags.insert(name.to_string(), value);
            }
        }
        Ok(Args { cmd, flags })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name).filter(|v| !v.is_empty()).ok_or_else(|| format!("{} needs --{name}", self.cmd))
    }

    fn dir(&self) -> PathBuf {
        self.get("dir").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(store::default_dir)
    }
}

fn main() -> ExitCode {
    // `edit` ends with your editor's own status, so its pane shows why an
    // editor that failed did.
    if let Ok(args) = Args::parse()
        && args.cmd == "edit"
    {
        return match edit(&args) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                say(&format!("rexnb: {e}"));
                ExitCode::FAILURE
            }
        };
    }
    let result = Args::parse().and_then(|args| match args.cmd.as_str() {
        "open" => open(&args),
        "add" => add(&args),
        "path" => path(&args),
        "pane" => pane(&args),
        "version" | "--version" | "-V" => {
            println!("rexnb {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command {other:?}\n{USAGE}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rexnb: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `--utc-offset SECS`: the zone log times are written in (see note::now).
fn take_offset(args: &Args) {
    note::set_utc_offset(args.get("utc-offset").and_then(|s| s.parse().ok()));
}

fn open(args: &Args) -> Result<(), String> {
    take_offset(args);
    let opts = app::Opts {
        dir: args.dir(),
        session: args.need("session")?.to_string(),
        editor: args.get("editor").map(str::to_string),
        open_in_editor: args.get("open-in") == Some("editor"),
        theme: args.get("theme").unwrap_or("dark").to_string(),
        mouse: args.get("mouse").is_some_and(|v| v != "false"),
        label: args.get("label").map(str::to_string),
        short: args.get("short").map(str::to_string),
        cwd: args.get("cwd").map(str::to_string),
    };
    // The pane runs in a folder named for its session: Rex reports every
    // pane's folder, which is how the Rex actions tell whose note it holds.
    if let Err(e) = Store::new(opts.dir.clone(), &opts.session).enter_pane_dir() {
        return Err(format!("can't use rexnb's folder: {e}"));
    }
    let log = app::log_path(&opts.dir);
    let mouse = opts.mouse;
    let (mut app, shared) = app::App::new(opts).map_err(|e| format!("can't open the note: {e}"))?;

    // Closing the pane hangs up the terminal: save, then go. ⌃C and ⌃\ only
    // ever reach rexnb while your editor (⌃O) has the terminal, and they are
    // the editor's: rexnb takes them and does nothing.
    let mut signals = Signals::new([SIGHUP, SIGTERM, SIGINT, SIGQUIT]).map_err(|e| e.to_string())?;
    let for_signals = shared.clone();
    std::thread::spawn(move || {
        for signal in signals.forever() {
            if signal == SIGINT || signal == SIGQUIT {
                continue;
            }
            app::flush(&for_signals);
            app::restore_terminal();
            std::process::exit(0);
        }
    });

    // A panic must not lose the note or leave the terminal in raw mode.
    panic::set_hook(Box::new(move |info| {
        app::restore_terminal();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "{} panic: {info}", chrono::Local::now().format("%F %T"));
        }
        eprintln!("rexnb crashed: {info}");
    }));

    let mut term = app::setup_terminal(mouse).map_err(|e| format!("can't set up the terminal: {e}"))?;
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| app.run(&mut term)));
    app::flush(&shared);
    app::restore_terminal();
    match outcome {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("crashed; the note was saved".into()),
    }
}

fn add(args: &Args) -> Result<(), String> {
    take_offset(args);
    let text = args.need("text")?.trim();
    if text.is_empty() {
        return Err("add needs some --text".into());
    }
    let store = Store::new(args.dir(), args.need("session")?);
    store.add_item(note::stamp_now(), text).map_err(|e| e.to_string())?;
    println!("{}", json!({ "ok": true, "path": store.note_path() }));
    Ok(())
}

/// The Rex block the session's note pane last ran in, as recorded by the
/// pane itself; empty when none is recorded. The Rex actions use it to tell a
/// note pane that came back from a server restart as a plain shell from
/// someone's own terminal.
fn pane(args: &Args) -> Result<(), String> {
    let store = Store::new(args.dir(), args.need("session")?);
    println!("{}", json!({ "pane": store.meta().pane }));
    Ok(())
}

fn path(args: &Args) -> Result<(), String> {
    let store = Store::new(args.dir(), args.need("session")?);
    println!("{}", store.note_path().display());
    Ok(())
}

/// A line on stderr. Never fails: after the pane is closed there is no
/// terminal to write to, and the merge must still happen.
fn say(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// How long `edit` waits for the note pane to let go of the handoff: only
/// while Rex opens this pane, so normally a moment.
const TAKE_UP_WAIT: Duration = Duration::from_secs(30);
/// Tries at merging back, a second apart, while the note is busy.
const MERGE_TRIES: u32 = 10;

/// Runs your editor on the note's working copy, in the editor's own pane,
/// and merges the copy back when the editor ends.
///
/// This process holds the edit lock for as long as your editor runs, so the
/// handoff lasts exactly as long as the editor does, wherever the note pane
/// goes meanwhile, and whether or not it is still open. Closing this pane
/// ends the editor (it gets the hang-up) and the merge still happens; if this
/// process is killed outright, the lock frees itself and whoever finds it
/// free merges the copy instead.
fn edit(args: &Args) -> Result<u8, String> {
    take_offset(args);
    let store = Store::new(args.dir(), args.need("session")?).with_lock_wait(store::LOCK_WAIT);
    let token = args.need("token")?;
    let cmd = args.need("run")?;

    // The note is open for as long as your editor runs (see store.rs).
    let started = Instant::now();
    let guard = loop {
        match store.edit_guard() {
            Ok(g) => break g,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && started.elapsed() < TAKE_UP_WAIT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("can't take the note from its pane: {e}")),
        }
    };
    let mut handoff = match store.handoff() {
        Some(h) if h.token == token && !h.started && store.has_edit() => h,
        // The note pane gave up on this edit before it got here.
        _ => return Err("this edit was called off; the note is unchanged. You can close this pane.".into()),
    };
    handoff.started = true;
    if let Ok(block) = std::env::var("REX_BLOCK")
        && !block.is_empty()
    {
        handoff.block = Some(block);
    }
    store.write_handoff(&handoff).map_err(|e| format!("can't start the edit: {e}"))?;

    // The editor takes ⌃C and ⌃\, and a hang-up (its pane closing) ends it,
    // not this: these only mark the signal seen, and your editor, started
    // after, gets them as usual.
    let seen = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGQUIT, SIGHUP, SIGTERM] {
        let _ = signal_hook::flag::register(signal, seen.clone());
    }
    let copy = store.edit_copy_path();
    let status = Command::new("/bin/sh").arg("-c").arg(format!("{cmd} \"$1\"")).arg("rexnb").arg(&copy).status();
    let code: u8 = match &status {
        Ok(s) => match s.code() {
            Some(c) => c.clamp(0, 255) as u8,
            None => {
                use std::os::unix::process::ExitStatusExt;
                128u8.saturating_add(s.signal().unwrap_or(0).clamp(0, 127) as u8)
            }
        },
        Err(_) => 127,
    };
    if let Err(e) = &status {
        say(&format!("rexnb: couldn't start your editor: {e}"));
    }

    // Merge back, waiting out a busy note. If it can't be done, everything
    // stays as it is (the handoff marked started), and the note pane or its
    // next start merges it once this has gone.
    let mut tries = 0;
    loop {
        match store.finish_edit() {
            Ok(_) => break,
            Err(_) if tries + 1 < MERGE_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(e) => {
                say(&format!("rexnb: your changes are kept in {}, not yet merged: {e}", copy.display()));
                return Ok(code.max(1));
            }
        }
    }
    handoff.exit = Some(code as i32);
    let _ = store.write_handoff(&handoff);
    drop(guard);
    Ok(code)
}
