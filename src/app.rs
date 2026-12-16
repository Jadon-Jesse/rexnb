//! The note pane: draws the note, edits it, and keeps it safe.
//!
//! The program does no work while nothing happens. It wakes for a key,
//! a resize or focus change, to save 300 ms after the last keystroke, and
//! for a cheap check of the file's size and time every few seconds (to pick
//! up a Session Note added from the palette). Everything else is on demand.
//!
//! The note is saved after a pause in typing, when the pane loses focus or
//! hides, and when the pane is closed (SIGHUP) or the program is told to
//! stop, from a signal thread that holds the latest text. A panic restores
//! the terminal and saves too.
//!
//! When the rexnb program is replaced (an upgrade), a running pane notices
//! on its next check, saves, and starts the new program in its place: the
//! same process and pane, the new code.
//!
//! Your own editor (⌃O) opens in a floating pane of its own, over this one,
//! on a working copy of the note. This pane's terminal is never handed to
//! another program, so nothing written to it can reach your editor.
//!
//! Each note pane runs in a folder named for its session
//! (`<dir>/panes/<session>`), which Rex reports for every pane: that is how
//! the Rex actions tell which session's note a pane holds.
//!
//! A pane always edits the note it shows, and its header names that note's
//! session. A tab moved to another session carries its note pane along: it
//! is still that note, named as such, and View there opens that session's
//! own note beside it.
//!
//! The Lua side talks to a running pane through its terminal input: a
//! bracketed paste that starts with [`MAGIC`] carries a JSON message
//! instead of text. That works on any host, because Rex relays a write to
//! a terminal to the server it runs on. Messages:
//!
//! ```text
//! {"op":"ctx","label":"api-work","short":null,                 the session's name,
//!  "cwd":"/Users/you/src/api","utc_offset":7200}             where you came from, your zone
//! {"op":"sync"}                                                the note changed on disk
//! {"op":"add","text":"deployed to staging"}                    a note (older actions)
//! ```
//!
//! Each message names its session (`"session"`); a pane ignores messages
//! for any session but its own.
//!
//! ```text
//! ```

use std::io::{self, Stdout, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{SetCursorStyle, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
    EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use serde_json::{Value, json};

use crate::editor::{Cur, Editor};
use crate::note::{self, Note};
use crate::store::{EditState, Handoff, Meta, Stamp, Store};
use crate::view::{self, Geometry, Status, Theme};

const SAVE_AFTER: Duration = Duration::from_millis(300);
const RETRY_AFTER: Duration = Duration::from_secs(2);
const CHECK_FOCUSED: Duration = Duration::from_secs(2);
const CHECK_HIDDEN: Duration = Duration::from_secs(4);
const RETICK: Duration = Duration::from_secs(30);
/// How long a passing remark ("rexnb was updated") stays in the status line.
const REMARK_FOR: Duration = Duration::from_secs(4);
/// The pane never waits long for the note's lock: a busy note is saved on
/// the next try instead, and the pane never freezes.
const PANE_LOCK_WAIT: Duration = Duration::from_millis(250);
/// After a failed save, a second Esc within this long hides the note anyway.
const HIDE_ANYWAY_FOR: Duration = Duration::from_secs(4);
/// The most a single paste can bring in.
const PASTE_MAX: usize = 1 << 20;
/// The most ⌃C copies at once: the clipboard write travels to the Rex app
/// as one terminal escape sequence.
const COPY_MAX: usize = 1 << 20;

/// Standard base64, for the clipboard escape sequence (OSC 52).
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = match chunk {
            [a, b, c] => (*a as u32) << 16 | (*b as u32) << 8 | *c as u32,
            [a, b] => (*a as u32) << 16 | (*b as u32) << 8,
            [a] => (*a as u32) << 16,
            _ => unreachable!(),
        };
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// How many lines, said plainly.
fn lines(n: usize) -> String {
    if n == 1 { "1 line".into() } else { format!("{n} lines") }
}
/// Marks a paste as a message from rexnb's Lua side. Private-use
/// characters: nothing a person pastes starts with them.
pub const MAGIC: &str = "\u{F8FF}rexnb\u{F8FF}";

pub struct Opts {
    pub dir: PathBuf,
    pub session: String,
    pub editor: Option<String>,
    pub open_in_editor: bool,
    pub theme: String,
    pub mouse: bool,
    /// The session's label, the short ID that tells it apart from another
    /// session with the same label (if there is one), and the folder of the
    /// pane you came from.
    pub label: Option<String>,
    pub short: Option<String>,
    pub cwd: Option<String>,
}

/// What the signal thread needs to save the note on its own.
pub struct Pending {
    pub store: Store,
    pub base: Note,
    pub local: Note,
    pub dirty: bool,
}

pub type Shared = Arc<Mutex<Pending>>;

/// Saves whatever hasn't been saved. Safe to call from any thread.
pub fn flush(shared: &Shared) {
    let Ok(mut p) = shared.lock() else { return };
    if p.dirty {
        // On the way out, wait the full time for the lock.
        let store = p.store.clone().with_lock_wait(crate::store::LOCK_WAIT);
        if let Ok(saved) = store.save(&p.base, &p.local, false) {
            p.base = saved.note;
            p.dirty = false;
        }
    }
}

type Term = Terminal<CrosstermBackend<Stdout>>;

pub fn setup_terminal(mouse: bool) -> io::Result<Term> {
    terminal::enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableBracketedPaste, EnableFocusChange, SetCursorStyle::BlinkingBar)?;
    if mouse {
        execute!(out, EnableMouseCapture)?;
    }
    let mut term = Terminal::new(CrosstermBackend::new(out))?;
    term.clear()?;
    Ok(term)
}

pub fn restore_terminal() {
    let mut out = io::stdout();
    let _ = execute!(
        out,
        DisableMouseCapture,
        DisableFocusChange,
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape,
        LeaveAlternateScreen,
        Show
    );
    let _ = terminal::disable_raw_mode();
    let _ = out.flush();
}

/// Talks to the Rex server through its CLI, off the UI thread.
#[derive(Clone)]
struct Rex {
    bin: PathBuf,
    session: String,
    block: Option<String>,
    /// Whether this server finds a session from a block in it (older ones,
    /// which can't move a tab between sessions, don't). Settled by the first
    /// clear answer.
    follows: Arc<OnceLock<bool>>,
}

impl Rex {
    fn from_env(session: &str) -> Self {
        let bin = std::env::var_os("REX_BIN_DIR")
            .map(|d| PathBuf::from(d).join("rex"))
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("rex"));
        let block = std::env::var("REX_BLOCK").ok().filter(|b| !b.is_empty());
        Rex { bin, session: session.to_string(), block, follows: Arc::default() }
    }

    /// A call about this pane, made in whichever session holds it now: a tab
    /// moved to another session takes its panes along, so hiding, the
    /// editor's pane and the label all follow the pane. (Rex takes a block's
    /// ID where a session goes, meaning the session that holds the block.)
    fn call(&self, method: &str, args: Value) -> Option<Value> {
        match self.pane_scope() {
            Some(block) => {
                let mut args = args;
                if let Some(fields) = args.as_object_mut() {
                    fields.remove("session_id");
                }
                self.run(&["--session", block], method, args)
            }
            None => self.call_as_given(method, args),
        }
    }

    /// The block to address calls by, when this server finds the session
    /// that holds it; else calls name the note's own session, as before.
    fn pane_scope(&self) -> Option<&str> {
        let block = self.block.as_deref()?;
        let follows = match self.follows.get() {
            Some(&f) => f,
            None => {
                let by_block = self.run(&["--session", block], "session.view", json!({})).is_some();
                let by_session =
                    by_block || self.call_as_given("session.view", json!({ "session_id": self.session })).is_some();
                // Both failing says nothing about the server: ask again later.
                if by_session {
                    let _ = self.follows.set(by_block);
                }
                by_block
            }
        };
        follows.then_some(block)
    }

    /// A call made as given: in the session it names (the note's own, for
    /// its name).
    fn call_as_given(&self, method: &str, args: Value) -> Option<Value> {
        self.run(&[], method, args)
    }

    fn run(&self, scope: &[&str], method: &str, args: Value) -> Option<Value> {
        let out = Command::new(&self.bin)
            .args(["--timeout", "3s", "api", "call"])
            .args(scope)
            .args([method, &args.to_string()])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }

    /// Whether the program in `block` has ended (or the pane is gone), by
    /// Rex's own answer. `None` when Rex didn't give a clear one: a failed
    /// or unanswered call is never taken to mean "ended".
    fn has_ended(&self, block: &str) -> Option<bool> {
        let process = json!({ "block_id": block, "args": {} });
        if let Some(p) = self.run(&["--session", block], "com.superlogical.terminal.process", process.clone()) {
            return Some(!p["child"].is_object());
        }
        // Rex couldn't find it from the block alone (an older server can't):
        // look through every session. Only a listing that worked throughout,
        // and doesn't have it, says it's gone.
        let list = self.call_as_given("session.list", json!({}))?;
        for s in list["sessions"].as_array()? {
            let id = s["session_id"].as_str()?;
            let blocks = self.call_as_given("session.list_blocks", json!({ "session_id": id }))?;
            if blocks["blocks"].as_array()?.iter().any(|b| b["block_id"].as_str() == Some(block)) {
                let mut args = process.clone();
                args["session_id"] = json!(id);
                let p = self.call_as_given("com.superlogical.terminal.process", args)?;
                return Some(!p["child"].is_object());
            }
        }
        Some(true)
    }

    /// The floating layer this pane is in.
    fn own_layer(&self) -> Option<String> {
        let block = self.block.as_deref()?;
        let view = self.call("session.view", json!({ "session_id": self.session }))?;
        for window in view["windows"].as_array()? {
            for layer in window["layers"].as_array().into_iter().flatten() {
                let ours = layer["blocks"].as_array().into_iter().flatten().any(|b| b["block_id"] == block);
                if ours && layer["kind"] == "floating" {
                    return layer["layer_id"].as_str().map(str::to_string);
                }
            }
        }
        None
    }

    /// Takes the pane out of the window without closing it: it keeps
    /// running, and leaves nothing on screen (a minimized pane would leave a
    /// capsule over the terminal). Focus goes back to the pane you were in.
    /// Off the UI thread; the answer says whether the pane went away.
    fn hide(&self) -> Receiver<bool> {
        let (tx, rx) = mpsc::channel();
        let Some(block) = self.block.clone() else {
            let _ = tx.send(false);
            return rx;
        };
        let rex = self.clone();
        std::thread::spawn(move || {
            let detached = rex.call("session.detach_block", json!({ "session_id": rex.session, "block_id": block }));
            let hidden = detached.is_some()
                // An older server, or a block outside any window: minimize instead.
                || rex.own_layer().is_some_and(|layer| {
                    rex.call(
                        "session.set_layer_state",
                        json!({ "session_id": rex.session, "layer_id": layer, "state": "minimized" }),
                    )
                    .is_some()
                });
            let _ = tx.send(hidden);
        });
        rx
    }

    /// The window this pane is in, and its floating layer's bounds.
    fn own_place(&self) -> Option<(String, Value)> {
        let block = self.block.as_deref()?;
        let view = self.call("session.view", json!({ "session_id": self.session }))?;
        for window in view["windows"].as_array()? {
            for layer in window["layers"].as_array().into_iter().flatten() {
                if layer["blocks"].as_array().into_iter().flatten().any(|b| b["block_id"] == block) {
                    return Some((window["window_id"].as_str()?.to_string(), layer["bounds"].clone()));
                }
            }
        }
        None
    }

    /// Opens a floating pane of its own, over this one, running `command`
    /// (`rexnb edit`, which runs your editor) through your shell, so it finds
    /// what your terminals find. Returns the new pane's block.
    fn open_editor(&self, command: Vec<String>, name: &str) -> Result<String, String> {
        let (window, bounds) = self.own_place().ok_or("this note isn't in a tab")?;
        let layout = json!({ "block": {
            "flavor": "com.superlogical.terminal.shell",
            "label": format!("{name} · your editor"),
            "options": {
                "command": command,
                "interactive": true,
                "exit": { "on_completion": true },
            },
        } });
        let made = self
            .call(
                "session.new_layer",
                json!({ "session_id": self.session, "window_id": window, "bounds": bounds, "focus": true, "layout": layout }),
            )
            .ok_or("Rex couldn't open a pane for your editor")?;
        made["block_ids"][0].as_str().map(str::to_string).ok_or_else(|| "Rex didn't say which pane it opened".into())
    }

    /// The last line a pane shows: an editor that failed says why there.
    fn last_line(&self, block: &str) -> Option<String> {
        let shown = self.call_on(
            "com.superlogical.terminal.format",
            json!({ "session_id": self.session, "block_id": block, "args": { "format": "text", "trim": true } }),
            block,
        )?;
        shown["content"].as_str()?.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
    }

    fn close(&self, block: &str) {
        self.call_on("block.close", json!({ "session_id": self.session, "block_id": block }), block);
    }

    fn focus(&self, block: &str) {
        self.call_on("session.focus_block", json!({ "session_id": self.session, "block_id": block }), block);
    }

    /// A call about `block`, made in whichever session holds it now: your
    /// editor's pane can be in another session than this one (its tab was
    /// moved). On a server that can't find a session from a block, in the
    /// note's own session, as before.
    fn call_on(&self, method: &str, mut args: Value, block: &str) -> Option<Value> {
        if self.pane_scope().is_none() {
            return self.call_as_given(method, args);
        }
        if let Some(fields) = args.as_object_mut() {
            fields.remove("session_id");
        }
        self.run(&["--session", block], method, args)
    }

    /// Focuses your editor, in whichever session holds it. When that isn't
    /// the session this pane is in, says which it is: it was focused there.
    /// The session's label, and its short ID when another session on this
    /// server has the same label (as `rex ls` tells them apart).
    fn naming(&self) -> Option<Naming> {
        // The note's own session, wherever this pane is now.
        let view = self.call_as_given("session.view", json!({ "session_id": self.session }))?;
        let label = view["label"].as_str()?.to_string();
        let list = self.call_as_given("session.list", json!({}))?;
        let twins = list["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["label"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(&label)))
            .count();
        Some((label, (twins > 1).then(|| short_id(&self.session))))
    }

    fn set_label(&self, label: String) {
        let Some(block) = self.block.clone() else { return };
        let rex = self.clone();
        std::thread::spawn(move || {
            rex.call(
                "session.set_block_label",
                json!({ "session_id": rex.session, "block_id": block, "label": label }),
            );
        });
    }
}

/// The last six characters of a session ID, as `rex ls` shows it.
pub fn short_id(session: &str) -> String {
    let id = session.trim_start_matches("session:");
    id[id.len().saturating_sub(6)..].to_string()
}

/// The note's name: the session's, with its short ID when another session
/// has the same name.
pub fn display_name(label: &str, short: Option<&str>) -> String {
    match short {
        Some(s) if !s.is_empty() => format!("{label} · {s}"),
        _ => label.to_string(),
    }
}

/// The pane's label: the session's name behind a pen, which is also how the
/// Lua side recognises a note pane.
///
/// A long label is shortened, never the short ID after it: that is what
/// tells two sessions with the same long name apart.
pub fn label_for(label: &str, short: Option<&str>) -> String {
    let label = label.trim();
    if label.is_empty() {
        return "✎ Session Notes".into();
    }
    let mut cut: String = label.chars().take(LABEL_MAX).collect();
    if label.chars().count() > LABEL_MAX {
        cut.push('…');
    }
    format!("✎ {}", display_name(&cut, short))
}

/// The most of a session's label a pane label keeps (Rex allows 128
/// characters in all).
const LABEL_MAX: usize = 80;

fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && (path == home || path.starts_with(&format!("{home}/"))) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

/// A program file's identity: its inode and time, which an upgrade changes.
fn exe_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(path).ok()?;
    Some((md.ino(), md.modified().ok()))
}

/// A session's label, and its short ID when another session shares it.
type Naming = (String, Option<String>);

/// Your editor at work on a working copy, in a pane of its own. The edit
/// belongs to `rexnb edit` in that pane (see store.rs); this pane only
/// watches the edit lock, which is held exactly as long as the editor runs.
struct Editing {
    /// The editor's pane, once known.
    block: Option<String>,
    /// Since when this pane has known of the edit.
    since: Instant,
    /// A check, in the background, that an editor that never started has
    /// ended: its answer, and when the last one was asked.
    probe: Option<Receiver<Option<bool>>>,
    probed_at: Option<Instant>,
    /// When to try again to merge a copy that couldn't be merged.
    retry_at: Option<Instant>,
}

impl Editing {
    fn new(block: Option<String>) -> Self {
        Editing { block, since: Instant::now(), probe: None, probed_at: None, retry_at: None }
    }
}

/// How an editor ended by its pane closing exits: 128 + SIGHUP.
const HANGUP_EXIT: i32 = 129;
/// How long an editor's pane may take to start before this pane starts
/// asking Rex whether it failed, and how often it asks.
const LAUNCH_GRACE: Duration = Duration::from_secs(5);
const PROBE_EVERY: Duration = Duration::from_secs(3);
/// An edit whose editor pane was never recorded (its note pane stopped
/// while opening it), and which nothing has taken up for this long, is
/// called off.
const UNCLAIMED_FOR: Duration = Duration::from_secs(60);

pub struct App {
    store: Store,
    ed: Editor,
    base: Note,
    saved_version: u64,
    theme: Theme,
    status: Status,
    last_edit: Instant,
    retry_at: Option<Instant>,
    last_check: Instant,
    last_tick: Instant,
    disk: Option<Stamp>,
    /// This program's file, and what it was when the pane started.
    exe: Option<(PathBuf, (u64, Option<SystemTime>))>,
    meta: Meta,
    scroll: usize,
    follow: bool,
    goal_x: Option<u16>,
    geo: Geometry,
    focused: bool,
    snapshot_done: bool,
    label_sent: Option<String>,
    /// Until when a second Esc hides a note that failed to save.
    hide_anyway: Option<Instant>,
    /// Errors in a row from the terminal; one is recovered from.
    term_errors: u32,
    /// Whether a working copy from an earlier run was merged in at start.
    recovered: Option<Result<(), String>>,
    /// When the passing remark in the status line goes.
    remark_until: Option<Instant>,
    /// The pane hiding itself, in the background.
    hiding: Option<Receiver<bool>>,
    /// The session's name, being looked up in the background.
    lookup: Option<Receiver<Option<Naming>>>,
    /// When Rex was last asked.
    last_lookup: Instant,
    /// Your editor, while it has the note.
    editing: Option<Editing>,
    /// Set when the pane should close.
    quit: bool,
    opts: Opts,
    rex: Rex,
    shared: Shared,
    redraw: bool,
}

impl App {
    pub fn new(opts: Opts) -> io::Result<(App, Shared)> {
        let store = Store::new(opts.dir.clone(), &opts.session).with_lock_wait(PANE_LOCK_WAIT);
        // An edit in your editor from before this pane started: if the editor
        // still runs, this pane waits for it as the one that opened it would;
        // if it ended without its copy merged (its pane was killed), merge
        // that in before anything else.
        let mut recovered = None;
        let mut editing = None;
        match store.edit_state() {
            Ok(EditState::Running(h) | EditState::Launching(h)) => editing = Some(Editing::new(h.block)),
            Ok(EditState::Ended { guard, .. }) => {
                let full = store.clone().with_lock_wait(crate::store::LOCK_WAIT);
                if full.has_edit() {
                    recovered = Some(full.finish_edit().map(|_| ()).map_err(|e| e.to_string()));
                }
                if !full.has_edit() {
                    full.end_handoff();
                }
                drop(guard);
            }
            Ok(EditState::Idle) | Err(_) => {}
        }
        let base = note::canon(&store.read()?);
        let ed = Editor::new(base.clone());
        let rex = Rex::from_env(&opts.session);
        let shared: Shared = Arc::new(Mutex::new(Pending {
            store: store.clone(),
            base: base.clone(),
            local: ed.note().clone(),
            dirty: false,
        }));
        let now = Instant::now();
        let app = App {
            disk: store.stamp(),
            exe: std::env::current_exe().ok().and_then(|p| exe_stamp(&p).map(|s| (p, s))),
            meta: store.meta(),
            store,
            saved_version: ed.version,
            ed,
            base,
            theme: view::theme(&opts.theme),
            status: Status::Quiet,
            last_edit: now,
            retry_at: None,
            last_check: now,
            last_tick: now,
            scroll: 0,
            follow: true,
            goal_x: None,
            geo: Geometry::default(),
            focused: true,
            snapshot_done: false,
            label_sent: None,
            hide_anyway: None,
            term_errors: 0,
            recovered,
            remark_until: None,
            hiding: None,
            lookup: None,
            last_lookup: now,
            editing,
            quit: false,
            rex,
            opts,
            shared: shared.clone(),
            redraw: true,
        };
        Ok((app, shared))
    }

    fn dirty(&self) -> bool {
        self.ed.version != self.saved_version
    }

    fn edited_label(&self) -> String {
        let modified = std::fs::metadata(self.store.note_path()).and_then(|m| m.modified());
        match modified {
            Ok(t) => {
                let secs = SystemTime::now().duration_since(t).map(|d| d.as_secs() as i64).unwrap_or(0);
                view::ago(secs)
            }
            Err(_) => "new note".into(),
        }
    }

    /// ⌃C: copies the note under the cursor, all of it, to the clipboard of
    /// the device you're using. It goes as a terminal clipboard write (OSC
    /// 52), which the Rex app takes from the focused pane, so it works the
    /// same for a session on another host.
    fn copy(&mut self) {
        let Cur { sec, idx, .. } = self.ed.cur;
        let text = note::tidy(self.ed.text(sec, idx));
        if text.is_empty() {
            return self.remark("nothing to copy");
        }
        if text.len() > COPY_MAX {
            return self.remark("too long to copy (over 1 MB): ⌃O opens it in your editor");
        }
        let mut out = io::stdout();
        let sent = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes())).and_then(|()| out.flush());
        match sent {
            Ok(()) => self.remark(&format!("copied {}", lines(text.lines().count()))),
            Err(e) => self.status = Status::Error(format!("couldn't copy: {e}")),
        }
    }

    /// A paste goes into the note under the cursor, as one note.
    fn paste(&mut self, text: &str) {
        if text.len() > PASTE_MAX {
            let mb = text.len() as f64 / (1 << 20) as f64;
            return self.remark(&format!("that's {mb:.1} MB: a paste can be up to 1 MB"));
        }
        let n = self.ed.paste(text);
        if n > 1 {
            self.remark(&format!("pasted {} into this note", lines(n)));
        }
    }

    /// A remark in the status line, for a few seconds.
    fn remark(&mut self, text: &str) {
        self.status = Status::Info(text.to_string());
        self.remark_until = Some(Instant::now() + REMARK_FOR);
        self.redraw = true;
    }

    fn name(&self) -> String {
        let label = self.meta.label.as_deref().filter(|l| !l.is_empty()).unwrap_or("Session");
        display_name(label, self.meta.short.as_deref())
    }

    /// Asks Rex, off the UI thread, for the session's name; `tick` takes the
    /// answer. Done when the pane starts, when it gets focus, and every half
    /// minute, so a renamed session's note follows.
    fn refresh_name(&mut self) {
        if self.lookup.is_some() || self.rex.block.is_none() {
            return;
        }
        self.last_lookup = Instant::now();
        let (tx, rx) = mpsc::channel();
        let rex = self.rex.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rex.naming());
        });
        self.lookup = Some(rx);
    }

    /// Takes in the session's name and where you came from, and keeps them
    /// with the note for `list`. `short` is the session's short ID when its
    /// name is shared, `Some(None)` when it isn't, `None` when unknown.
    fn set_context(&mut self, label: Option<String>, short: Option<Option<String>>, cwd: Option<String>) {
        let mut meta = self.meta.clone();
        meta.session_id = Some(self.opts.session.clone());
        // Which block this note's pane is, so a pane that comes back from a
        // server restart as a plain shell can be told from your own terminals.
        if self.rex.block.is_some() {
            meta.pane = self.rex.block.clone();
        }
        if let Some(label) = label.filter(|l| !l.is_empty()) {
            meta.label = Some(label);
        }
        if let Some(short) = short {
            meta.short = short.filter(|s| !s.is_empty());
        }
        if let Some(cwd) = cwd.filter(|c| !c.is_empty()) {
            meta.branch = crate::store::git_branch(Path::new(&cwd));
            meta.cwd = Some(cwd);
        }
        if meta != self.meta {
            if let Err(e) = self.store.write_meta(&meta) {
                self.status = Status::Error(format!("can't save context: {e}"));
            }
            self.meta = meta;
            self.redraw = true;
        }
        // The file carries the name too, for anyone reading it elsewhere.
        let name = self.name();
        self.ed.set_name(&name);
        self.sync_label();
    }

    /// A message from the Lua side, sent as a marked paste.
    fn message(&mut self, body: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(body) else { return };
        if msg["session"].as_str().is_some_and(|s| s != self.opts.session) {
            return; // for another session's note (a tab moved between sessions)
        }
        let text = |k: &str| msg[k].as_str().map(str::to_string);
        match msg["op"].as_str() {
            Some("sync") => self.check_disk(true),
            Some("ctx") => {
                if let Some(secs) = msg["utc_offset"].as_i64() {
                    note::set_utc_offset(i32::try_from(secs).ok());
                }
                let short = msg.get("label").map(|_| text("short"));
                self.set_context(text("label"), short, text("cwd"));
                // Sent when the note is opened: show it as it is on disk now.
                self.check_disk(false);
                self.redraw = true;
            }
            Some("add") => {
                if let Some(t) = text("text") {
                    self.ed.add_item(note::stamp_now(), &t);
                    self.ed.break_run();
                    self.publish();
                    self.save();
                }
            }
            _ => {}
        }
    }

    fn place(&self) -> String {
        let cwd = self.meta.cwd.as_deref().map(tilde).unwrap_or_default();
        match (cwd.is_empty(), self.meta.branch.as_deref().filter(|b| !b.is_empty())) {
            (false, Some(b)) => format!("{cwd} · {b}"),
            (true, Some(b)) => b.to_string(),
            _ => cwd,
        }
    }

    fn publish(&self) {
        if let Ok(mut p) = self.shared.lock() {
            p.base = self.base.clone();
            p.local = self.ed.note().clone();
            p.dirty = self.dirty();
        }
    }

    fn save(&mut self) {
        if !self.dirty() {
            return;
        }
        let local = self.ed.note().clone();
        match self.store.save(&self.base, &local, !self.snapshot_done) {
            Ok(saved) => {
                if saved.wrote {
                    self.snapshot_done = true;
                }
                if saved.pulled && saved.note != note::canon(&local) {
                    self.ed.take_outside(saved.note.clone());
                }
                self.base = saved.note;
                self.saved_version = self.ed.version;
                self.ed.break_run();
                if matches!(self.status, Status::Error(_)) {
                    self.status = Status::Quiet;
                }
                self.retry_at = None;
                self.disk = self.store.stamp();
            }
            Err(e) => {
                self.status = Status::Error(format!("not saved: {e}"));
                self.retry_at = Some(Instant::now() + RETRY_AFTER);
            }
        }
        self.publish();
        self.redraw = true;
    }

    /// Picks up changes made to the file from elsewhere.
    fn check_disk(&mut self, force: bool) {
        self.last_check = Instant::now();
        let stamp = self.store.stamp();
        if stamp == self.disk && !force {
            return;
        }
        if self.dirty() {
            // Saving merges what's on disk with what's here.
            self.save();
            return;
        }
        match self.store.read() {
            Ok(remote) => {
                let remote = note::canon(&remote);
                if remote != self.base {
                    self.ed.take_outside(remote.clone());
                    self.saved_version = self.ed.version;
                    self.base = remote;
                    self.publish();
                }
                self.disk = stamp;
            }
            Err(e) => self.status = Status::Error(format!("can't read the note: {e}")),
        }
        self.redraw = true;
    }

    fn sync_label(&mut self) {
        let name = self.meta.label.as_deref().filter(|l| !l.is_empty()).unwrap_or("Session");
        let label = label_for(name, self.meta.short.as_deref());
        if self.label_sent.as_deref() != Some(label.as_str()) {
            self.rex.set_label(label.clone());
            self.label_sent = Some(label);
        }
    }

    fn hide(&mut self) {
        self.save();
        let asked_twice = self.hide_anyway.is_some_and(|until| Instant::now() < until);
        if self.dirty() && !asked_twice {
            // Don't put a note away out of sight while it isn't saved.
            let why = match &self.status {
                Status::Error(m) => m.clone(),
                _ => "not saved".into(),
            };
            self.status = Status::Error(format!("{why} · esc again hides"));
            self.hide_anyway = Some(Instant::now() + HIDE_ANYWAY_FOR);
            self.redraw = true;
            return;
        }
        self.hide_anyway = None;
        self.hiding = Some(self.rex.hide());
    }

    fn next_wake(&self) -> Duration {
        let now = Instant::now();
        let mut at = self.last_check + if self.focused { CHECK_FOCUSED } else { CHECK_HIDDEN };
        at = at.min(self.last_tick + RETICK);
        if let Some(until) = self.remark_until {
            at = at.min(until);
        }
        if self.lookup.is_some() || self.hiding.is_some() {
            at = at.min(now + Duration::from_millis(50));
        }
        if self.editing.is_some() {
            at = at.min(now + Duration::from_millis(250));
        }
        if self.dirty() {
            at = at.min(self.retry_at.unwrap_or(self.last_edit + SAVE_AFTER));
        }
        at.saturating_duration_since(now)
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if self.dirty() && now >= self.retry_at.unwrap_or(self.last_edit + SAVE_AFTER) {
            self.save();
        }
        let every = if self.focused { CHECK_FOCUSED } else { CHECK_HIDDEN };
        if now >= self.last_check + every {
            self.check_disk(false);
        }
        if now >= self.last_tick + RETICK {
            self.last_tick = now;
            self.redraw = true;
        }
        if self.remark_until.is_some_and(|until| now >= until) {
            self.remark_until = None;
            if matches!(self.status, Status::Info(_)) {
                self.status = Status::Quiet;
                self.redraw = true;
            }
        }
        if let Some(rx) = &self.hiding {
            match rx.try_recv() {
                Ok(true) | Err(mpsc::TryRecvError::Disconnected) => self.hiding = None,
                Ok(false) => {
                    self.hiding = None;
                    self.status = Status::Error("couldn't put the note away here: ⌘' hides it".into());
                    self.redraw = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.lookup {
            match rx.try_recv() {
                Ok(found) => {
                    self.lookup = None;
                    if let Some((label, short)) = found {
                        self.set_context(Some(label), Some(short), None);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.lookup = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if now >= self.last_lookup + RETICK {
            self.refresh_name();
        }
        if self.editing.is_some() {
            self.watch_editor();
        }
    }

    /// Whether the rexnb program on disk is no longer the one running.
    /// One stat call, on each wake.
    fn upgraded(&self) -> bool {
        if self.editing.is_some() {
            return false; // after your editor closes
        }
        match &self.exe {
            Some((path, was)) => exe_stamp(path).is_some_and(|now| now != *was),
            None => false,
        }
    }

    /// Saves and runs the new rexnb in this process, with the same
    /// arguments. If that fails, carries on as before.
    fn restart(&mut self, term: &mut Term) -> io::Result<()> {
        use std::os::unix::process::CommandExt;
        self.save();
        if self.dirty() {
            return Ok(()); // not saved: keep running, and try again later
        }
        let Some((path, _)) = self.exe.clone() else { return Ok(()) };
        restore_terminal();
        let err = Command::new(&path).args(std::env::args_os().skip(1)).env("REXNB_RESTARTED", "1").exec();
        // Still here: the new program couldn't start. Keep the old one going.
        self.exe = exe_stamp(&path).map(|s| (path, s));
        terminal::enable_raw_mode()?;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableFocusChange,
            SetCursorStyle::BlinkingBar
        )?;
        term.clear()?;
        self.status = Status::Error(format!("couldn't start the new rexnb: {err}"));
        self.redraw = true;
        Ok(())
    }

    fn draw(&mut self, term: &mut Term) -> io::Result<()> {
        let name = self.meta.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| "Session".into());
        let short = self.meta.short.clone();
        let place = self.place();
        let edited = self.edited_label();
        let (ed, theme, status) = (&self.ed, &self.theme, &self.status);
        let (scroll, follow) = (&mut self.scroll, self.follow);
        let mut geo = self.geo;
        term.draw(|frame| {
            let area = frame.area();
            let (pos, g, _) = view::draw(
                area,
                frame.buffer_mut(),
                view::Frame {
                    ed,
                    theme,
                    name: &name,
                    short: short.as_deref(),
                    place: &place,
                    edited: &edited,
                    status,
                    scroll,
                    follow,
                },
            );
            geo = g;
            if let Some(p) = pos {
                frame.set_cursor_position(p);
            }
        })?;
        self.geo = geo;
        self.follow = false;
        self.redraw = false;
        Ok(())
    }

    pub fn run(&mut self, term: &mut Term) -> io::Result<()> {
        let (label, short, cwd) = (self.opts.label.take(), self.opts.short.take(), self.opts.cwd.take());
        if std::env::var_os("REXNB_RESTARTED").is_some() {
            // Started again after an upgrade: the arguments are from when the
            // pane first opened, and the context file is newer.
            self.remark("rexnb was updated");
            self.opts.open_in_editor = false;
            self.set_context(None, None, None);
        } else {
            let short = label.as_ref().map(|_| short);
            self.set_context(label, short, cwd);
        }
        self.refresh_name();
        if self.editing.is_some() {
            // Started while your editor has the note (this pane was closed
            // and opened again, say): it is still the editor's.
            self.status = Status::Info("your editor has the note: ⌃O goes back to it".into());
        }
        match self.recovered.take() {
            Some(Ok(())) => self.remark("brought back changes from your editor"),
            Some(Err(e)) => self.status = Status::Error(format!("your editor's changes are kept, not yet merged: {e}")),
            None => {}
        }
        if self.opts.open_in_editor {
            self.draw(term)?;
            self.external();
        }
        loop {
            if let Err(e) = self.step(term) {
                self.term_errors += 1;
                if self.term_errors > 1 {
                    return Err(e);
                }
                // Something left the terminal in a state we don't expect:
                // take it back and set it up again, once.
                let _ = self.resume_terminal(term);
                self.redraw = true;
                continue;
            }
            self.term_errors = 0;
            self.tick();
            if self.quit {
                return Ok(());
            }
            if self.upgraded() {
                self.restart(term)?;
            }
        }
    }

    /// Draws if needed, waits for the next event or deadline, and handles it.
    fn step(&mut self, term: &mut Term) -> io::Result<()> {
        if self.redraw {
            self.draw(term)?;
        }
        if event::poll(self.next_wake())? {
            self.handle(event::read()?)?;
            // Take everything already waiting before drawing again.
            while event::poll(Duration::ZERO)? {
                self.handle(event::read()?)?;
            }
        }
        Ok(())
    }

    fn handle(&mut self, ev: Event) -> io::Result<()> {
        let before = self.ed.version;
        match ev {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.key(key)?;
                self.follow = true;
            }
            Event::Paste(text) => match text.strip_prefix(MAGIC) {
                Some(body) => self.message(body),
                None if self.editing.is_some() => {}
                None => {
                    self.paste(&text);
                    self.goal_x = None;
                    self.follow = true;
                }
            },
            Event::FocusGained => {
                self.focused = true;
                self.check_disk(false);
                self.refresh_name();
            }
            Event::FocusLost => {
                self.focused = false;
                self.save();
            }
            Event::Mouse(m) => self.mouse(m.kind, m.column, m.row),
            _ => {}
        }
        if self.ed.version != before && self.dirty() {
            self.last_edit = Instant::now();
            self.retry_at = None;
            self.publish();
        }
        self.redraw = true;
        Ok(())
    }

    fn vertical(&mut self, delta: isize) {
        let lay = view::layout(&self.ed, self.geo.body.width);
        let goal = match self.goal_x {
            Some(g) => g,
            None => lay.locate(&self.ed, self.ed.cur).map_or(0, |(_, x)| x),
        };
        match lay.vertical(&self.ed, delta, goal) {
            Some(cur) => {
                // Up into a folded note: it opens out, and the cursor goes to
                // its last line, as if it had been open all along.
                let from_below = delta < 0 && (cur.sec, cur.idx) != (self.ed.cur.sec, self.ed.cur.idx);
                let opens = from_below && lay.folded(cur.sec, cur.idx);
                self.ed.set_cursor(cur);
                if opens {
                    let open = view::layout(&self.ed, self.geo.body.width);
                    if let Some(at) = open.last_row_of(cur.sec, cur.idx).and_then(|ri| open.hit(&self.ed, ri, goal)) {
                        self.ed.set_cursor(at);
                    }
                }
            }
            None if delta < 0 => self.ed.home(),
            None => self.ed.end(),
        }
        self.goal_x = Some(goal);
    }

    fn key(&mut self, key: KeyEvent) -> io::Result<()> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let page = (self.geo.body.height as isize - 2).max(1);
        if !matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown) {
            self.goal_x = None;
        }
        if let Some(editing) = &self.editing {
            // Your editor has the note: this pane only shows it. ⌃O goes back
            // to the editor; Esc still hides.
            let block = editing.block.clone();
            match key.code {
                KeyCode::Esc => self.hide(),
                KeyCode::Char('c') if ctrl => self.copy(),
                KeyCode::Char('o') if ctrl => match block {
                    Some(block) => self.go_to_editor(&block),
                    None => self.status = Status::Info("your editor's pane is still opening".into()),
                },
                _ => self.status = Status::Info("your editor has the note: ⌃O goes back to it".into()),
            }
            return Ok(());
        }
        match key.code {
            KeyCode::Esc => self.hide(),
            KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
                'c' => self.copy(),
                'x' => {
                    if self.ed.delete_note() {
                        self.remark("deleted · ⌃Z brings it back");
                    }
                }
                's' => {
                    // Saving is automatic; asked for, it says so once.
                    self.ed.break_run();
                    self.save();
                    if !matches!(self.status, Status::Error(_)) {
                        self.remark("saved");
                    }
                }
                'z' if shift => {
                    self.ed.redo();
                }
                'z' => {
                    self.ed.undo();
                }
                'y' => {
                    self.ed.redo();
                }
                't' => {
                    self.ed.toggle_done();
                }
                'n' => self.ed.new_note(),
                'o' => self.external(),
                'a' => self.ed.home(),
                'e' => self.ed.end(),
                'k' => self.ed.kill(),
                'u' => self.ed.delete_to_start(),
                'w' => self.ed.delete_word_back(),
                'd' => self.ed.delete(),
                'h' => self.ed.backspace(),
                'b' => self.ed.left(),
                'f' => self.ed.right(),
                'p' => self.vertical(-1),
                _ => {}
            },
            KeyCode::Char('b') if alt => self.ed.word_left(),
            KeyCode::Char('f') if alt => self.ed.word_right(),
            KeyCode::Char(c) if !alt => {
                let mut buf = [0u8; 4];
                self.ed.insert(c.encode_utf8(&mut buf));
            }
            KeyCode::Enter => self.ed.enter(),
            KeyCode::Tab | KeyCode::BackTab => self.ed.switch_section(),
            KeyCode::Backspace if alt || ctrl => self.ed.delete_word_back(),
            KeyCode::Backspace => self.ed.backspace(),
            KeyCode::Delete => self.ed.delete(),
            KeyCode::Left if alt || ctrl => self.ed.word_left(),
            KeyCode::Right if alt || ctrl => self.ed.word_right(),
            KeyCode::Left => self.ed.left(),
            KeyCode::Right => self.ed.right(),
            KeyCode::Up if alt => self.ed.prev_note(),
            KeyCode::Down if alt => self.ed.next_note(),
            KeyCode::Up => self.vertical(-1),
            KeyCode::Down => self.vertical(1),
            KeyCode::PageUp => self.vertical(-page),
            KeyCode::PageDown => self.vertical(page),
            KeyCode::Home if ctrl => self.ed.doc_start(),
            KeyCode::End if ctrl => self.ed.doc_end(),
            KeyCode::Home => self.ed.home(),
            KeyCode::End => self.ed.end(),
            _ => {}
        }
        Ok(())
    }

    fn mouse(&mut self, kind: MouseEventKind, col: u16, row: u16) {
        let body = self.geo.body;
        match kind {
            MouseEventKind::ScrollUp => self.scroll = self.scroll.saturating_sub(3),
            MouseEventKind::ScrollDown => self.scroll += 3,
            MouseEventKind::Down(MouseButton::Left) if row >= body.y && row < body.y + body.height => {
                let lay = view::layout(&self.ed, body.width);
                let ri = self.scroll + (row - body.y) as usize;
                if let Some(cur) = lay.hit(&self.ed, ri, col.saturating_sub(body.x)) {
                    self.ed.set_cursor(cur);
                    self.follow = true;
                }
            }
            _ => {}
        }
    }

    /// Puts the terminal back the way the note pane uses it.
    fn resume_terminal(&mut self, term: &mut Term) -> io::Result<()> {
        terminal::enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(out, EnterAlternateScreen, EnableBracketedPaste, EnableFocusChange, SetCursorStyle::BlinkingBar)?;
        if self.opts.mouse {
            execute!(out, EnableMouseCapture)?;
        }
        term.clear()
    }

    /// Hands the note to your own editor, and takes it back when it closes.
    ///
    /// The editor opens in a floating pane of its own, laid over this one,
    /// through your shell, so it finds what your terminals find. It gets a
    /// working copy, never the note: anything added to the note meanwhile
    /// (a Session Note, say) is merged with the editor's changes, under the
    /// note's lock, when it closes. This pane's own terminal is never handed
    /// over, so nothing meant for rexnb can reach the editor.
    ///
    /// The edit belongs to `rexnb edit`, which runs the editor in that pane
    /// and merges its copy back when it ends; this pane only watches.
    fn external(&mut self) {
        if let Some(editing) = &self.editing {
            if let Some(block) = editing.block.clone() {
                self.go_to_editor(&block);
            }
            return;
        }
        self.save();
        if self.dirty() {
            self.status = Status::Error("not opened in your editor: the note isn't saved".into());
            return;
        }
        // An edit already under way (from before this pane started, or
        // another pane of this note): go to it instead.
        let guard = match self.store.edit_state() {
            Ok(EditState::Idle) => match self.store.edit_guard() {
                Ok(g) => g,
                Err(e) => {
                    self.status = Status::Error(format!("not opened in your editor: {e}"));
                    return;
                }
            },
            Ok(EditState::Running(h) | EditState::Launching(h)) => {
                self.editing = Some(Editing::new(h.block.clone()));
                if let Some(block) = &h.block {
                    self.go_to_editor(block);
                }
                self.redraw = true;
                return;
            }
            Ok(EditState::Ended { handoff, guard }) => {
                // A copy left by an editor that was stopped: merge it first.
                self.editing = Some(Editing::new(handoff.as_ref().and_then(|h| h.block.clone())));
                self.end_edit(handoff, guard);
                if self.editing.is_some() || self.dirty() {
                    return;
                }
                match self.store.edit_guard() {
                    Ok(g) => g,
                    Err(e) => {
                        self.status = Status::Error(format!("not opened in your editor: {e}"));
                        return;
                    }
                }
            }
            Err(e) => {
                self.status = Status::Error(format!("not opened in your editor: {e}"));
                return;
            }
        };
        let full = self.store.clone().with_lock_wait(crate::store::LOCK_WAIT);
        let token = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        );
        if let Err(e) = full.begin_edit(&self.base, &token) {
            self.status = Status::Error(format!("not opened in your editor: {e}"));
            return;
        }
        match self.rex.open_editor(self.edit_command(&token), &self.name()) {
            Ok(block) => {
                // Recorded before letting go, so whoever looks next can find
                // the editor; `rexnb edit` takes the handoff up from here.
                if let Some(mut h) = full.handoff() {
                    h.block = Some(block.clone());
                    let _ = full.write_handoff(&h);
                }
                drop(guard);
                self.editing = Some(Editing::new(Some(block)));
                self.remark_until = None;
                self.status = Status::Info("your editor has the note: it comes back here when it closes".into());
            }
            Err(e) => {
                // Nothing changed: tidy the copy away.
                let _ = full.finish_edit();
                full.end_handoff();
                drop(guard);
                self.status = Status::Error(format!("not opened in your editor: {e}"));
            }
        }
        self.redraw = true;
    }

    /// The command the editor's pane runs: `rexnb edit`, running your editor
    /// on the working copy.
    fn edit_command(&self, token: &str) -> Vec<String> {
        // Linux names a program replaced since it started "… (deleted)": the
        // new one is at the same path.
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(|s| s.trim_end_matches(" (deleted)").to_string()))
            .unwrap_or_else(|| "rexnb".into());
        let mut command = vec![exe, "edit".into(), "--session".into(), self.opts.session.clone()];
        command.extend(["--dir".into(), self.opts.dir.display().to_string(), "--token".into(), token.into()]);
        command.extend(["--run".into(), self.editor_cmd()]);
        if let Some(offset) = note::utc_offset() {
            command.extend(["--utc-offset".into(), offset.to_string()]);
        }
        command
    }

    /// Your editor's command: the one you set, else your shell's own choice,
    /// as your terminals have it.
    fn editor_cmd(&self) -> String {
        self.opts.editor.clone().filter(|e| !e.trim().is_empty()).unwrap_or_else(|| "${VISUAL:-${EDITOR:-vi}}".into())
    }

    /// Looks, on each wake while your editor has the note, at where the edit
    /// stands. Only the edit lock says the editor has ended; Rex is asked
    /// only about an editor pane that never started, and only a clear answer
    /// from it calls the edit off.
    fn watch_editor(&mut self) {
        let Some(editing) = &mut self.editing else { return };
        let now = Instant::now();
        if editing.retry_at.is_some_and(|at| now < at) {
            return;
        }
        match self.store.edit_state() {
            // Try again on the next wake.
            Err(_) => {}
            Ok(EditState::Running(h)) => {
                if h.block.is_some() {
                    editing.block = h.block;
                }
                editing.probe = None;
            }
            Ok(EditState::Launching(h)) => {
                if h.block.is_some() {
                    editing.block = h.block.clone();
                }
                self.watch_launch(h);
            }
            // Finished by another pane of this note.
            Ok(EditState::Idle) => {
                self.editing = None;
                self.check_disk(true);
                self.come_back();
            }
            Ok(EditState::Ended { handoff, guard }) => self.end_edit(handoff, guard),
        }
    }

    /// An editor pane that hasn't started `rexnb edit` yet: its shell may
    /// be slow, or it may have failed. Calls the edit off only once Rex says
    /// plainly that the pane's program has ended or the pane is gone.
    fn watch_launch(&mut self, handoff: Handoff) {
        let Some(editing) = &mut self.editing else { return };
        let now = Instant::now();
        let Some(block) = handoff.block.clone() else {
            if now.duration_since(editing.since) >= UNCLAIMED_FOR {
                self.call_off(&handoff, None);
            }
            return;
        };
        if let Some(rx) = &editing.probe {
            match rx.try_recv() {
                Ok(Some(true)) => {
                    editing.probe = None;
                    self.call_off(&handoff, Some(&block));
                }
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => editing.probe = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        let due = editing.probed_at.is_none_or(|at| now.duration_since(at) >= PROBE_EVERY);
        if now.duration_since(editing.since) >= LAUNCH_GRACE && due {
            let (tx, rx) = mpsc::channel();
            let rex = self.rex.clone();
            std::thread::spawn(move || {
                let _ = tx.send(rex.has_ended(&block));
            });
            editing.probe = Some(rx);
            editing.probed_at = Some(now);
        }
    }

    /// Calls off an edit whose editor never started, if it still hasn't:
    /// the working copy is untouched, so it is tidied away.
    fn call_off(&mut self, handoff: &Handoff, block: Option<&str>) {
        let Ok(guard) = self.store.edit_guard() else { return };
        let full = self.store.clone().with_lock_wait(crate::store::LOCK_WAIT);
        match full.handoff() {
            Some(h) if h.token == handoff.token && !h.started => {}
            _ => return, // taken up meanwhile: watch it as usual
        }
        let why = block.and_then(|b| self.rex.last_line(b));
        if let Err(e) = full.finish_edit() {
            self.status = Status::Error(format!("your editor's changes are kept, not yet merged: {e}"));
            return;
        }
        full.end_handoff();
        drop(guard);
        if let Some(b) = block {
            self.rex.close(b);
        }
        self.editing = None;
        self.status = Status::Error(match why {
            Some(line) => format!("your editor didn't start: {line}"),
            None => "your editor didn't start".into(),
        });
        self.check_disk(true);
        self.come_back();
    }

    /// The edit is over: the lock is free, so the editor has ended. Merges
    /// any working copy `rexnb edit` couldn't (it was stopped first), ends
    /// the handoff, and says how the editor ended if it failed. `guard` is
    /// the edit lock, held until then.
    fn end_edit(&mut self, handoff: Option<Handoff>, guard: std::fs::File) {
        let full = self.store.clone().with_lock_wait(crate::store::LOCK_WAIT);
        let mut merged = false;
        if full.has_edit() {
            match full.finish_edit() {
                Ok(Some(saved)) => {
                    self.take_saved(saved);
                    merged = true;
                }
                Ok(None) => {}
                Err(e) => {
                    // Kept, and tried again shortly.
                    self.status = Status::Error(format!("your editor's changes are kept, not yet merged: {e}"));
                    if let Some(editing) = &mut self.editing {
                        editing.retry_at = Some(Instant::now() + RETRY_AFTER);
                    }
                    return;
                }
            }
        }
        full.end_handoff();
        drop(guard);
        self.editing = None;
        self.status = Status::Quiet;
        if !merged {
            self.check_disk(true);
        }
        let block = handoff.as_ref().and_then(|h| h.block.clone());
        match handoff.and_then(|h| h.exit) {
            Some(0) => {}
            // Its pane was closed (the editor got the hang-up): what it had
            // saved is merged; that's no failure.
            Some(HANGUP_EXIT) => self.remark("your editor's pane was closed: what it saved is kept"),
            Some(code) => {
                // An editor that fails leaves its pane open with the reason:
                // show it here, and close that pane.
                let why = block.as_deref().and_then(|b| self.rex.last_line(b));
                if let Some(b) = &block {
                    self.rex.close(b);
                }
                let cmd = self.editor_cmd();
                let name = cmd.split_whitespace().next().unwrap_or("your editor").to_string();
                self.status = Status::Error(match why {
                    Some(line) => format!("{name}: {line}"),
                    None => format!("{name} ended with status {code}"),
                });
            }
            // Its pane was closed or killed before the editor finished: what
            // it had saved is merged.
            None if merged => self.remark("brought back changes from your editor"),
            None => {}
        }
        self.come_back();
    }

    /// Focuses your editor's pane.
    fn go_to_editor(&mut self, block: &str) {
        self.rex.focus(block);
        self.status = Status::Info("your editor has the note: ⌃O goes back to it".into());
        self.redraw = true;
    }

    /// Back to the note, after your editor.
    fn come_back(&mut self) {
        if let Some(block) = self.rex.block.clone() {
            self.rex.focus(&block);
        }
        self.follow = true;
        self.redraw = true;
    }

    /// Takes in a save made outside the editor's own path (a merged working
    /// copy), as an outside change.
    fn take_saved(&mut self, saved: crate::store::Saved) {
        self.ed.take_outside(saved.note.clone());
        self.base = saved.note;
        self.saved_version = self.ed.version;
        self.disk = self.store.stamp();
        self.publish();
    }
}

/// Where a panic is written, since the pane may close before anyone reads it.
pub fn log_path(dir: &Path) -> PathBuf {
    dir.join("rexnb.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        assert_eq!(base64("✎ note".as_bytes()), "4pyOIG5vdGU=");
    }

    #[test]
    fn a_long_name_keeps_the_id_that_tells_it_apart() {
        let long = "a-very-long-session-name-".repeat(6);
        let one = label_for(&long, Some("5baf6a"));
        let two = label_for(&long, Some("e42c04"));
        assert_ne!(one, two);
        assert!(one.ends_with("… · 5baf6a"), "{one}");
        assert!(one.chars().count() <= 128, "Rex allows 128 characters");
        assert_eq!(label_for("api", None), "✎ api");
        assert_eq!(label_for("  ", None), "✎ Session Notes");
    }
}
