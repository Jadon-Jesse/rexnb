//! Where notes live and how they are written.
//!
//! ```text
//! <dir>/notes/<session>.md     the note: plain markdown
//! <dir>/notes/<session>.json   context Rex last saw: session label, folder, branch
//! <dir>/notes/<session>.lock   held while the note is read and written
//! <dir>/history/<session>/     the last few versions, before each editing run
//! ```
//!
//! Every write goes to a temporary file that is synced and then renamed over
//! the note, so a crash or a full disk leaves the old note whole. Writers
//! (the note pane, `rexnb add`, your editor's merge) take the lock, read what is on
//! disk, merge, and write, so none can lose another's change. Waiting for the
//! lock has a limit: a writer that can't get it fails rather than hanging, or
//! writing late after its caller has given up.
//!
//! Your own editor (⌃O) never edits the note itself. It gets a working copy,
//! and its changes are merged back under the lock when it closes:
//!
//! ```text
//! <dir>/notes/.<session>.edit.md        the working copy your editor has open
//! <dir>/notes/.<session>.edit-base.md   the note as it was when the editor opened
//! <dir>/notes/.<session>.edit.json      the handoff: which editor, and how it ended
//! <dir>/notes/.<session>.edit.lock      held for as long as the editor runs
//! ```
//!
//! The handoff belongs to the editor, not to the note pane that started it.
//! `rexnb edit` runs in the editor's own pane: it holds the edit lock while
//! your editor runs, and merges the working copy back itself when the editor
//! ends. The system lets go of that lock when the process ends, however it
//! ends, so "the lock is free" means the editor has ended: no question to
//! Rex is needed, and none that goes unanswered can end an edit early. A note
//! pane that moves, hides, closes or starts again only watches the lock. If
//! the editor's pane is killed before it could merge, whoever next finds the
//! lock free (a note pane, or the next start) merges the working copy, so
//! nothing written there is lost.
//!
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::note::{self, Note};

const HISTORY_KEEP: usize = 12;
/// How long an editor's pane may take to start `rexnb edit`, past which the
/// edit is over (`rexnb edit` itself waits at most half a minute).
pub const STALE_LAUNCH: Duration = Duration::from_secs(120);

/// The handoff of a note to your editor, recorded beside its working copy.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Handoff {
    /// Names this handoff, so a `rexnb edit` that starts late can't take up
    /// another one.
    pub token: String,
    /// The editor's pane, once Rex has opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    /// Set once `rexnb edit` holds the lock and your editor runs under it.
    #[serde(default)]
    pub started: bool,
    /// How your editor ended, once its working copy is merged back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
}

/// Where an edit in your editor stands (see `Store::edit_state`).
pub enum EditState {
    /// No edit.
    Idle,
    /// Your editor is running: its process holds the edit lock.
    Running(Handoff),
    /// The editor's pane is open, its shell still starting.
    Launching(Handoff),
    /// Nothing holds the lock any more: the editor has ended. `guard` is the
    /// lock, now held by the caller, which merges any working copy left (if
    /// `rexnb edit` was stopped before it could) and ends the handoff.
    Ended { handoff: Option<Handoff>, guard: File },
}
/// How long a writer waits for the note's lock before giving up.
pub const LOCK_WAIT: Duration = Duration::from_secs(3);

/// The default data directory: `$REXNB_DIR`, else `$XDG_DATA_HOME/rexnb`,
/// else `~/.local/share/rexnb`.
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("REXNB_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|d| Path::new(d).is_absolute()) {
        return PathBuf::from(dir).join("rexnb");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/".into());
    PathBuf::from(home).join(".local/share/rexnb")
}

/// The file name a session's note is kept under: its ID without the
/// `session:` prefix, with anything unexpected replaced.
pub fn key_for(session_id: &str) -> String {
    let id = session_id.strip_prefix("session:").unwrap_or(session_id);
    let key: String =
        id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if key.is_empty() { "_".into() } else { key }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
    pub key: String,
    /// How long to wait for the lock (see [`LOCK_WAIT`]).
    pub lock_wait: Duration,
}

/// What Rex last told us about a session: its label, and the folder and
/// branch of the pane you came from. Written by the note pane, read by
/// `rexnb list`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub session_id: Option<String>,
    pub label: Option<String>,
    /// The session's short ID, when another session has the same label.
    pub short: Option<String>,
    /// The Rex block the note pane last ran in. Block IDs survive a server
    /// restart, so this tells a note pane that came back as a plain shell
    /// from someone's own terminal.
    pub pane: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
}

/// A cheap fingerprint of a file, to notice changes without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl Store {
    pub fn new(dir: PathBuf, session_or_key: &str) -> Self {
        Store { dir, key: key_for(session_or_key), lock_wait: LOCK_WAIT }
    }

    /// The same store, waiting at most `wait` for the lock.
    pub fn with_lock_wait(mut self, wait: Duration) -> Self {
        self.lock_wait = wait;
        self
    }

    pub fn notes_dir(&self) -> PathBuf {
        self.dir.join("notes")
    }
    pub fn note_path(&self) -> PathBuf {
        self.notes_dir().join(format!("{}.md", self.key))
    }
    pub fn meta_path(&self) -> PathBuf {
        self.notes_dir().join(format!("{}.json", self.key))
    }
    fn lock_path(&self) -> PathBuf {
        self.notes_dir().join(format!("{}.lock", self.key))
    }
    /// The folder a session's note pane runs in. Rex reports every pane's
    /// folder, so this is how a pane shows which session's note it holds.
    pub fn pane_dir(&self) -> PathBuf {
        self.dir.join("panes").join(&self.key)
    }

    /// Makes the pane's folder (private) and moves into it.
    pub fn enter_pane_dir(&self) -> io::Result<()> {
        let dir = self.pane_dir();
        fs::create_dir_all(&dir)?;
        for d in [&self.dir, &self.dir.join("panes"), &dir] {
            let _ = fs::set_permissions(d, fs::Permissions::from_mode(0o700));
        }
        std::env::set_current_dir(&dir)
    }

    fn edit_path(&self) -> PathBuf {
        self.notes_dir().join(format!(".{}.edit.md", self.key))
    }
    fn edit_base_path(&self) -> PathBuf {
        self.notes_dir().join(format!(".{}.edit-base.md", self.key))
    }
    fn edit_lock_path(&self) -> PathBuf {
        self.notes_dir().join(format!(".{}.edit.lock", self.key))
    }
    fn handoff_path(&self) -> PathBuf {
        self.notes_dir().join(format!(".{}.edit.json", self.key))
    }
    fn history_dir(&self) -> PathBuf {
        self.dir.join("history").join(&self.key)
    }

    fn ensure_dirs(&self) -> io::Result<()> {
        for dir in [&self.dir, &self.notes_dir()] {
            if !dir.exists() {
                fs::create_dir_all(dir)?;
            }
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    /// Holds the note's lock until dropped. Waits at most `lock_wait` for
    /// another writer to finish, then fails with `WouldBlock`.
    pub fn lock(&self) -> io::Result<File> {
        self.ensure_dirs()?;
        let file = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(self.lock_path())?;
        let deadline = Instant::now() + self.lock_wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "the note is busy: another program holds its lock",
                    ));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
    }

    /// The note's text, or `None` when there is no note yet.
    pub fn read_text(&self) -> io::Result<Option<String>> {
        match fs::read(self.note_path()) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn read(&self) -> io::Result<Note> {
        Ok(self.read_text()?.map(|t| note::parse(&t)).unwrap_or_default())
    }

    pub fn stamp(&self) -> Option<Stamp> {
        let md = fs::metadata(self.note_path()).ok()?;
        Some(Stamp { modified: md.modified().ok(), len: md.len() })
    }

    pub fn meta(&self) -> Meta {
        fs::read(self.meta_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn write_meta(&self, meta: &Meta) -> io::Result<()> {
        self.ensure_dirs()?;
        let text = serde_json::to_string(meta).map_err(io::Error::other)?;
        write_atomic(&self.meta_path(), &text)
    }

    /// Copies the note as it is now into history, keeping the newest few.
    pub fn snapshot(&self, text: &str) -> io::Result<()> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let dir = self.history_dir();
        if !dir.exists() {
            fs::create_dir_all(&dir)?;
            for d in [self.dir.join("history"), dir.clone()] {
                let _ = fs::set_permissions(d, fs::Permissions::from_mode(0o700));
            }
        }
        let name = format!("{}.md", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        write_atomic(&dir.join(name), text)?;
        let mut versions: Vec<PathBuf> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        versions.sort();
        let extra = versions.len().saturating_sub(HISTORY_KEEP);
        for old in &versions[..extra] {
            let _ = fs::remove_file(old);
        }
        Ok(())
    }

    /// Merges `local` (edited from `base`) with whatever is on disk now,
    /// writes the result if it differs from the disk, and returns it in
    /// canonical form. `snapshot_first` keeps a copy of the old text first.
    pub fn save(&self, base: &Note, local: &Note, snapshot_first: bool) -> io::Result<Saved> {
        let _lock = self.lock()?;
        let disk_text = self.read_text()?;
        let remote = disk_text.as_deref().map(note::parse).unwrap_or_default();
        let merged = note::canon(&note::merge(base, &note::canon(local), &remote));
        let text = note::serialize(&merged);
        let wrote = disk_text.as_deref() != Some(text.as_str());
        if wrote {
            if snapshot_first && let Some(old) = &disk_text {
                // History is a safety net: failing to keep it must not stop the save.
                let _ = self.snapshot(old);
            }
            write_atomic(&self.note_path(), &text)?;
        }
        Ok(Saved { note: merged, wrote, pulled: remote != *base })
    }

    /// Starts an edit in your own editor: writes a working copy of `base`
    /// (the note as it is on disk now), keeps `base` beside it so the edit can
    /// be merged back later, and records the handoff, named by `token`, for
    /// `rexnb edit` to take up. Call it holding the edit guard. Returns the
    /// working copy's path.
    pub fn begin_edit(&self, base: &Note, token: &str) -> io::Result<PathBuf> {
        self.ensure_dirs()?;
        let text = note::serialize(base);
        write_atomic(&self.edit_base_path(), &text)?;
        write_atomic(&self.edit_path(), &text)?;
        self.write_handoff(&Handoff { token: token.into(), ..Handoff::default() })?;
        Ok(self.edit_path())
    }

    /// Whether an edit that `rexnb edit` never took up is too old for it to.
    fn launch_is_stale(&self) -> bool {
        fs::metadata(self.edit_base_path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > STALE_LAUNCH)
    }

    pub fn edit_copy_path(&self) -> PathBuf {
        self.edit_path()
    }

    /// The handoff to your editor, if one is recorded.
    pub fn handoff(&self) -> Option<Handoff> {
        let text = fs::read_to_string(self.handoff_path()).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Records the handoff. Call it holding the edit guard.
    pub fn write_handoff(&self, handoff: &Handoff) -> io::Result<()> {
        self.ensure_dirs()?;
        let text = serde_json::to_string(handoff).map_err(io::Error::other)?;
        write_atomic(&self.handoff_path(), &text)
    }

    /// Forgets the handoff, once its working copy is merged. Call it holding
    /// the edit guard.
    pub fn end_handoff(&self) {
        let _ = fs::remove_file(self.handoff_path());
    }

    /// Where the edit in your editor stands. Nothing here asks Rex: whether
    /// the editor still runs is whether its process holds the edit lock.
    pub fn edit_state(&self) -> io::Result<EditState> {
        let guard = match self.edit_guard() {
            Ok(g) => g,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                return Ok(EditState::Running(self.handoff().unwrap_or_default()));
            }
            Err(e) => return Err(e),
        };
        let handoff = self.handoff();
        let copy = self.has_edit();
        Ok(match handoff {
            None if !copy => EditState::Idle,
            // Written, and the editor's pane opened, but `rexnb edit` hasn't
            // taken it up yet: its shell is still starting. Not for ever:
            // past STALE_LAUNCH it never will (`rexnb edit` gives up waiting
            // long before), and it's over.
            Some(h) if copy && !h.started && !self.launch_is_stale() => EditState::Launching(h),
            // Nothing holds the lock, so whatever ran the editor has ended:
            // the caller, holding `guard`, merges what is left and tidies up.
            handoff => EditState::Ended { handoff, guard },
        })
    }

    /// Held while your editor has the working copy open, so nothing else
    /// merges it back from under it. Fails at once with `WouldBlock` when
    /// another pane holds it.
    pub fn edit_guard(&self) -> io::Result<File> {
        self.ensure_dirs()?;
        let file =
            OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(self.edit_lock_path())?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                Err(io::Error::new(io::ErrorKind::WouldBlock, "the note is open in an editor elsewhere"))
            }
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }

    /// Whether a working copy is waiting to be merged back (or, while your
    /// editor runs, is open in it).
    pub fn has_edit(&self) -> bool {
        self.edit_path().exists()
    }

    /// Merges the working copy back into the note, under the lock, with
    /// whatever changed on disk meanwhile; then removes it. Without the base
    /// beside it, everything in the working copy is kept alongside the disk.
    /// `Ok(None)` when there was no working copy.
    pub fn finish_edit(&self) -> io::Result<Option<Saved>> {
        let mut edited = match fs::read(self.edit_path()) {
            Ok(bytes) => note::parse(&String::from_utf8_lossy(&bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let base = match fs::read(self.edit_base_path()) {
            Ok(bytes) => note::canon(&note::parse(&String::from_utf8_lossy(&bytes))),
            Err(_) => Note::default(),
        };
        note::stamp_changes(&base, &mut edited, &note::stamp_now());
        let saved = self.save(&base, &edited, true)?;
        // Only once the merge is on disk.
        let _ = fs::remove_file(self.edit_path());
        let _ = fs::remove_file(self.edit_base_path());
        Ok(Some(saved))
    }

    /// Adds a note, stamped, to the end of Next.
    pub fn add_item(&self, stamp: String, text: &str) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut note = self.read()?;
        note::add_item(&mut note, stamp, text);
        write_atomic(&self.note_path(), &note::serialize(&note))
    }
}

pub struct Saved {
    /// The note now on disk.
    pub note: Note,
    /// Whether the file was written.
    pub wrote: bool,
    /// Whether the disk held changes made elsewhere, now merged in.
    pub pulled: bool,
}

/// The git branch of `dir` (or the short commit, when detached), read from
/// `.git/HEAD` in it or the nearest folder above. Worktrees, whose `.git` is
/// a file pointing elsewhere, work too.
pub fn git_branch(dir: &Path) -> Option<String> {
    let mut at = Some(dir);
    while let Some(d) = at {
        let dot = d.join(".git");
        let head = if dot.is_dir() {
            fs::read_to_string(dot.join("HEAD")).ok()
        } else if let Ok(link) = fs::read_to_string(&dot) {
            link.strip_prefix("gitdir:").map(str::trim).and_then(|g| {
                let g = Path::new(g);
                let g = if g.is_absolute() { g.to_path_buf() } else { d.join(g) };
                fs::read_to_string(g.join("HEAD")).ok()
            })
        } else {
            None
        };
        if let Some(head) = head {
            let head = head.trim();
            return Some(match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(7).collect(),
            });
        }
        at = d.parent();
    }
    None
}

/// Writes `text` to `path` so that the file is either the old one or the
/// new one, never a mix: a synced temporary file renamed over it.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("note");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        // Make the rename itself durable. Best effort: not every
        // filesystem lets a directory be synced.
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::{Item, parse};

    fn temp_store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("rexnb-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::new(dir, "session:01a2-abc")
    }

    #[test]
    fn finds_the_branch_of_a_folder_inside_a_repo() {
        let root = std::env::temp_dir().join(format!("rexnb-git-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feat/auth\n").unwrap();
        assert_eq!(git_branch(&root.join("src/deep")).as_deref(), Some("feat/auth"));
        // A worktree: .git is a file.
        let wt = root.join("wt");
        fs::create_dir_all(root.join(".git/worktrees/wt")).unwrap();
        fs::write(root.join(".git/worktrees/wt/HEAD"), "0123456789abcdef\n").unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), format!("gitdir: {}\n", root.join(".git/worktrees/wt").display())).unwrap();
        assert_eq!(git_branch(&wt).as_deref(), Some("0123456"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_are_safe_file_names() {
        assert_eq!(key_for("session:01a23e21-3caf-79cb"), "01a23e21-3caf-79cb");
        assert_eq!(key_for("../../etc/passwd"), "______etc_passwd");
        assert_eq!(key_for(""), "_");
    }

    #[test]
    fn save_creates_merges_and_skips_identical_writes() {
        let store = temp_store("save");
        let base = Note::default();
        let mut local = Note::default();
        local.next.push(Item::new("first", Some("2026-12-04 09:00:00".into())));
        let saved = store.save(&base, &local, true).unwrap();
        assert!(saved.wrote);
        assert_eq!(store.read().unwrap().next[0].text, "first");

        // A note added "from the palette" while the editor has unsaved work.
        store.add_item("2026-12-04 10:00:00".into(), "from elsewhere").unwrap();
        let base = saved.note;
        let mut local = base.clone();
        local.next.push(Item::new("step", Some("2026-12-04 10:00:05".into())));
        let saved = store.save(&base, &local, false).unwrap();
        assert!(saved.pulled);
        let texts: Vec<_> = saved.note.next.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["first", "step", "from elsewhere"]);

        let again = store.save(&saved.note, &saved.note, false).unwrap();
        assert!(!again.wrote, "an unchanged note is not rewritten");
        assert_eq!(parse(&store.read_text().unwrap().unwrap()), saved.note);
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn a_held_lock_fails_fast_instead_of_hanging() {
        let store = temp_store("lockwait").with_lock_wait(Duration::from_millis(150));
        store.add_item("2026-12-04 10:00:00".into(), "x").unwrap();
        let held = store.lock().unwrap();
        let started = Instant::now();
        let err = store.add_item("2026-12-04 10:00:01".into(), "blocked").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() < Duration::from_secs(1));
        drop(held);
        // Nothing was written late, and the next try works.
        assert_eq!(store.read().unwrap().next.len(), 1);
        store.add_item("2026-12-04 10:00:02".into(), "now").unwrap();
        assert_eq!(store.read().unwrap().next.len(), 2);
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn an_edit_in_your_editor_keeps_notes_added_meanwhile() {
        let store = temp_store("edit");
        store.add_item("2026-12-04 09:00:00".into(), "first note").unwrap();
        let base = store.read().unwrap();
        let copy = store.begin_edit(&base, "t").unwrap();
        // While the editor is open: a quick capture lands on disk.
        store.add_item("2026-12-04 09:05:00".into(), "quick capture").unwrap();
        // The editor saves its copy, made before the capture, with a change.
        let text = fs::read_to_string(&copy).unwrap().replace("first note", "first note, edited");
        fs::write(&copy, text).unwrap();
        let saved = store.finish_edit().unwrap().unwrap();
        let texts: Vec<_> = saved.note.next.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["first note, edited", "quick capture"]);
        assert!(!store.has_edit(), "the working copy is gone once merged");
        assert_eq!(store.read().unwrap(), saved.note);
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn a_working_copy_left_by_a_crash_is_merged_on_the_next_start() {
        let store = temp_store("crash");
        store.add_item("2026-12-04 09:00:00".into(), "a").unwrap();
        let copy = store.begin_edit(&store.read().unwrap(), "t").unwrap();
        let text = fs::read_to_string(&copy).unwrap().replace("## Log", "- [ ] written in the editor\n\n## Log");
        fs::write(&copy, text).unwrap();
        // rexnb stopped here. Next start:
        assert!(store.has_edit());
        store.finish_edit().unwrap();
        let texts: Vec<_> = store.read().unwrap().next.iter().map(|i| i.text.clone()).collect();
        assert_eq!(texts, ["a", "written in the editor"]);
        // Without the base beside it, the copy is kept alongside the disk.
        let copy = store.begin_edit(&store.read().unwrap(), "t").unwrap();
        fs::remove_file(store.edit_base_path()).unwrap();
        store.add_item("2026-12-04 09:10:00".into(), "b").unwrap();
        let _ = copy;
        store.finish_edit().unwrap();
        let texts: Vec<_> = store.read().unwrap().next.iter().map(|i| i.text.clone()).collect();
        assert_eq!(texts, ["a", "written in the editor", "b"]);
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn the_edit_lasts_exactly_as_long_as_the_editor_holds_the_lock() {
        let store = temp_store("handoff");
        store.add_item("2026-12-04 09:00:00".into(), "old line").unwrap();
        assert!(matches!(store.edit_state().unwrap(), EditState::Idle));

        // The note pane starts the edit, then lets go while the editor's
        // pane opens.
        let pane = store.edit_guard().unwrap();
        let copy = store.begin_edit(&store.read().unwrap(), "tok").unwrap();
        drop(pane);
        assert!(matches!(store.edit_state().unwrap(), EditState::Launching(h) if h.token == "tok"));

        // `rexnb edit` takes it up and holds the lock while the editor runs.
        let editor = store.edit_guard().unwrap();
        let mut h = store.handoff().unwrap();
        h.started = true;
        h.block = Some("block:editor".into());
        store.write_handoff(&h).unwrap();
        // Any number of looks meanwhile (a moved, hidden or restarted note
        // pane) see it running, and none can end it.
        for _ in 0..3 {
            match store.edit_state().unwrap() {
                EditState::Running(h) => assert_eq!(h.block.as_deref(), Some("block:editor")),
                _ => panic!("the editor still holds the lock"),
            }
        }
        assert!(store.has_edit() && store.edit_base_path().exists(), "copy and base stay while the editor runs");

        // The editor saves a replacement, then is killed before it could
        // merge: the lock frees itself, and whoever looks next merges.
        let text = fs::read_to_string(&copy).unwrap().replace("old line", "new line");
        fs::write(&copy, text).unwrap();
        drop(editor);
        match store.edit_state().unwrap() {
            EditState::Ended { handoff, guard } => {
                assert!(handoff.unwrap().started);
                store.finish_edit().unwrap();
                store.end_handoff();
                drop(guard);
            }
            _ => panic!("a free lock means the editor has ended"),
        }
        let texts: Vec<_> = store.read().unwrap().next.iter().map(|i| i.text.clone()).collect();
        assert_eq!(texts, ["new line"], "replaced, not duplicated");
        assert!(matches!(store.edit_state().unwrap(), EditState::Idle));
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn an_edit_merged_by_its_editor_reports_how_it_ended() {
        let store = temp_store("handoff-done");
        let editor = store.edit_guard().unwrap();
        store.begin_edit(&store.read().unwrap(), "tok").unwrap();
        // What `rexnb edit` does when the editor ends.
        store.finish_edit().unwrap();
        let mut h = store.handoff().unwrap();
        h.started = true;
        h.exit = Some(1);
        store.write_handoff(&h).unwrap();
        drop(editor);
        match store.edit_state().unwrap() {
            EditState::Ended { handoff, .. } => assert_eq!(handoff.unwrap().exit, Some(1)),
            _ => panic!("ended"),
        }
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn an_editor_that_never_started_is_waited_for_only_a_while() {
        let store = temp_store("stale-launch");
        store.add_item("2026-12-04 09:00:00".into(), "a").unwrap();
        store.begin_edit(&store.read().unwrap(), "tok").unwrap();
        // Its pane may still be starting.
        assert!(matches!(store.edit_state().unwrap(), EditState::Launching(_)));
        // Long after, nothing will take it up: the edit is over.
        let old = SystemTime::now() - STALE_LAUNCH - Duration::from_secs(1);
        File::options().write(true).open(store.edit_base_path()).unwrap().set_modified(old).unwrap();
        assert!(matches!(store.edit_state().unwrap(), EditState::Ended { .. }));
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn history_keeps_the_newest_versions() {
        let store = temp_store("history");
        store.add_item("2026-12-04 10:00:00".into(), "x").unwrap();
        for i in 0..HISTORY_KEEP + 3 {
            fs::create_dir_all(store.history_dir()).unwrap();
            fs::write(store.history_dir().join(format!("20261204-0000{i:02}.md")), "old").unwrap();
        }
        store.snapshot("now").unwrap();
        assert_eq!(fs::read_dir(store.history_dir()).unwrap().count(), HISTORY_KEEP);
        let _ = fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn files_are_private() {
        let store = temp_store("perm");
        store.add_item("2026-12-04 10:00:00".into(), "x").unwrap();
        let mode = fs::metadata(store.note_path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_dir_all(&store.dir);
    }
}
