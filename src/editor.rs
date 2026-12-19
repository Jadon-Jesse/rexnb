//! Editing a note without ever breaking its shape.
//!
//! The note is two lists: Next, the notes still open, and Log, the notes
//! that are done. The cursor is always in one note, at a byte offset on a
//! grapheme boundary. Next always has at least one note to type into; Log
//! may be empty. Section headings are not text, so they can't be deleted
//! or mistyped.
//!
//! Every note keeps its times: added on its first keystroke, edited when it
//! changes later on, done when it moves to the log.

use chrono::NaiveDateTime;
use unicode_segmentation::UnicodeSegmentation;

use crate::note::{self, Item, Note};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sec {
    Next,
    Log,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cur {
    pub sec: Sec,
    pub idx: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Type,
    Delete,
    Other,
}

const UNDO_LIMIT: usize = 400;
/// Undo keeps at most this much note text in all; past it, the oldest steps
/// go (a few large pastes would otherwise keep hundreds of copies).
const UNDO_BYTES: usize = 16 << 20;
/// Changes this soon after a note was added count as writing it, not as
/// editing it.
const EDIT_GRACE_SECS: i64 = 120;

pub struct Editor {
    note: Note,
    pub cur: Cur,
    undo: Vec<(Note, Cur)>,
    redo: Vec<(Note, Cur)>,
    last: Option<Kind>,
    /// Bumped by every change, so callers can tell when to save.
    pub version: u64,
    /// Where times come from (a fixed clock in tests).
    clock: fn() -> String,
}

fn prev_boundary(s: &str, col: usize) -> usize {
    s[..col].grapheme_indices(true).next_back().map(|(i, _)| i).unwrap_or(0)
}

fn next_boundary(s: &str, col: usize) -> usize {
    s[col..].graphemes(true).next().map(|g| col + g.len()).unwrap_or(s.len())
}

fn word_left(s: &str, col: usize) -> usize {
    let before = &s[..col];
    let trimmed = before.trim_end();
    match trimmed.rfind(char::is_whitespace) {
        Some(i) => i + trimmed[i..].chars().next().map_or(1, char::len_utf8),
        None => 0,
    }
}

fn word_right(s: &str, col: usize) -> usize {
    let after = &s[col..];
    let skip = after.len() - after.trim_start().len();
    let rest = &after[skip..];
    col + skip + rest.find(char::is_whitespace).unwrap_or(rest.len())
}

/// The start of the line `col` is on, within a note of several lines.
fn line_start(s: &str, col: usize) -> usize {
    s[..col].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the line `col` is on (before its line break, if any).
fn line_end(s: &str, col: usize) -> usize {
    s[col..].find('\n').map_or(s.len(), |i| col + i)
}

fn text_bytes(note: &Note) -> usize {
    note.next.iter().chain(&note.log).map(|i| i.text.len()).sum()
}

fn seconds_between(a: &str, b: &str) -> Option<i64> {
    let (a, b): (NaiveDateTime, NaiveDateTime) = (note::parse_stamp(a)?, note::parse_stamp(b)?);
    Some((b - a).num_seconds())
}

impl Editor {
    pub fn new(note: Note) -> Self {
        let mut e = Editor {
            note,
            cur: Cur { sec: Sec::Next, idx: 0, col: 0 },
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            version: 0,
            clock: note::stamp_now,
        };
        e.ensure_shape();
        e.cur = e.resume_point();
        e
    }

    #[cfg(test)]
    pub fn with_clock(note: Note, clock: fn() -> String) -> Self {
        let mut e = Editor::new(note);
        e.clock = clock;
        e
    }

    pub fn note(&self) -> &Note {
        &self.note
    }

    /// Sets the session's name, which the note's file carries. Not an edit
    /// you can undo, but it is saved.
    pub fn set_name(&mut self, name: &str) {
        if self.note.name != name {
            self.note.name = name.to_string();
            self.version += 1;
        }
    }

    /// Where the cursor goes when a note opens: the end of the last note in
    /// Next, where you'd carry on.
    fn resume_point(&self) -> Cur {
        let last = self.note.next.len() - 1;
        Cur { sec: Sec::Next, idx: last, col: self.note.next[last].text.len() }
    }

    /// Next always has a note to type into.
    fn ensure_shape(&mut self) {
        if self.note.next.is_empty() {
            self.note.next.push(Item::default());
        }
    }

    /// Takes in changes that arrived from outside the pane (a Session Note,
    /// your own editor, another writer), already merged into `merged`.
    /// The undo and redo history is moved onto them too: every step is
    /// rebased with the same three-way merge, so undoing your own edit later
    /// never takes away a note that arrived since.
    pub fn take_outside(&mut self, merged: Note) {
        let snapshots = self.undo.iter_mut().chain(self.redo.iter_mut()).map(|(note, _)| note);
        note::rebase_history(&self.note, &merged, snapshots);
        self.replace(merged);
    }

    /// Replaces the note (with one merged from disk, say), keeping the
    /// cursor on the same note where it can.
    fn replace(&mut self, note: Note) {
        let anchor = self.list(self.cur.sec).get(self.cur.idx).cloned();
        let sec = self.cur.sec;
        self.note = note;
        self.ensure_shape();
        if let Some(item) = anchor
            && let Some(i) = self.list(sec).iter().position(|x| *x == item)
        {
            self.cur.idx = i;
        }
        self.clamp();
        self.last = None;
    }

    fn clamp(&mut self) {
        if self.cur.sec == Sec::Log && self.note.log.is_empty() {
            self.cur = self.resume_point();
            return;
        }
        let len = self.len(self.cur.sec);
        if self.cur.idx >= len {
            self.cur.idx = len - 1;
        }
        let text = self.text(self.cur.sec, self.cur.idx);
        let mut col = self.cur.col.min(text.len());
        while !text.is_char_boundary(col) {
            col -= 1;
        }
        self.cur.col = col;
    }

    fn list(&self, sec: Sec) -> &Vec<Item> {
        match sec {
            Sec::Next => &self.note.next,
            Sec::Log => &self.note.log,
        }
    }

    fn list_mut(&mut self, sec: Sec) -> &mut Vec<Item> {
        match sec {
            Sec::Next => &mut self.note.next,
            Sec::Log => &mut self.note.log,
        }
    }

    pub fn len(&self, sec: Sec) -> usize {
        self.list(sec).len()
    }

    pub fn item(&self, sec: Sec, idx: usize) -> &Item {
        &self.list(sec)[idx]
    }

    pub fn text(&self, sec: Sec, idx: usize) -> &str {
        &self.list(sec)[idx].text
    }

    fn cur_text(&self) -> &str {
        self.text(self.cur.sec, self.cur.idx)
    }

    /// Records that the note under the cursor changed: its added time if
    /// it's new, else its edited time (unless it was only just added).
    fn touch(&mut self, sec: Sec, idx: usize) {
        let now = (self.clock)();
        let item = &mut self.list_mut(sec)[idx];
        match &item.added {
            None => item.added = Some(now),
            Some(added) => {
                if seconds_between(added, &now).is_none_or(|s| s > EDIT_GRACE_SECS) {
                    item.edited = Some(now);
                }
            }
        }
    }

    // ---- undo ------------------------------------------------------------

    /// Records the state before a change. Runs of typing (or of deleting)
    /// undo together; anything else is its own step.
    fn checkpoint(&mut self, kind: Kind) {
        if kind == Kind::Other || self.last != Some(kind) {
            self.undo.push((self.note.clone(), self.cur));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            let mut kept: usize = self.undo.iter().map(|(n, _)| text_bytes(n)).sum();
            while kept > UNDO_BYTES && self.undo.len() > 1 {
                kept -= text_bytes(&self.undo.remove(0).0);
            }
        }
        self.redo.clear();
        self.last = Some(kind);
        self.version += 1;
    }

    /// Ends the current run of typing, so the next keystroke starts a new
    /// undo step (on cursor moves, pauses, and saves).
    pub fn break_run(&mut self) {
        self.last = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some((note, cur)) = self.undo.pop() else { return false };
        self.redo.push((std::mem::replace(&mut self.note, note), self.cur));
        self.cur = cur;
        self.after_history()
    }

    pub fn redo(&mut self) -> bool {
        let Some((note, cur)) = self.redo.pop() else { return false };
        self.undo.push((std::mem::replace(&mut self.note, note), self.cur));
        self.cur = cur;
        self.after_history()
    }

    fn after_history(&mut self) -> bool {
        self.ensure_shape();
        self.clamp();
        self.last = None;
        self.version += 1;
        true
    }

    // ---- moving between notes ---------------------------------------------

    fn field_after(&self, sec: Sec, idx: usize) -> Option<(Sec, usize)> {
        if idx + 1 < self.len(sec) {
            Some((sec, idx + 1))
        } else if sec == Sec::Next && !self.note.log.is_empty() {
            Some((Sec::Log, 0))
        } else {
            None
        }
    }

    fn field_before(&self, sec: Sec, idx: usize) -> Option<(Sec, usize)> {
        if idx > 0 {
            Some((sec, idx - 1))
        } else if sec == Sec::Log {
            Some((Sec::Next, self.note.next.len() - 1))
        } else {
            None
        }
    }

    fn go(&mut self, sec: Sec, idx: usize, at_end: bool) {
        let col = if at_end { self.text(sec, idx).len() } else { 0 };
        self.cur = Cur { sec, idx, col };
        self.last = None;
    }

    pub fn set_cursor(&mut self, cur: Cur) {
        self.cur = cur;
        self.clamp();
        self.last = None;
    }

    pub fn left(&mut self) {
        if self.cur.col > 0 {
            self.cur.col = prev_boundary(self.cur_text(), self.cur.col);
        } else if let Some((s, i)) = self.field_before(self.cur.sec, self.cur.idx) {
            self.go(s, i, true);
        }
        self.last = None;
    }

    pub fn right(&mut self) {
        if self.cur.col < self.cur_text().len() {
            self.cur.col = next_boundary(self.cur_text(), self.cur.col);
        } else if let Some((s, i)) = self.field_after(self.cur.sec, self.cur.idx) {
            self.go(s, i, false);
        }
        self.last = None;
    }

    pub fn word_left(&mut self) {
        if self.cur.col == 0 {
            return self.left();
        }
        self.cur.col = word_left(self.cur_text(), self.cur.col);
        self.last = None;
    }

    pub fn word_right(&mut self) {
        if self.cur.col == self.cur_text().len() {
            return self.right();
        }
        self.cur.col = word_right(self.cur_text(), self.cur.col);
        self.last = None;
    }

    /// To the start of the line (of a note of several lines, the line the
    /// cursor is on).
    pub fn home(&mut self) {
        self.cur.col = line_start(self.cur_text(), self.cur.col);
        self.last = None;
    }

    pub fn end(&mut self) {
        self.cur.col = line_end(self.cur_text(), self.cur.col);
        self.last = None;
    }

    /// ⌥↓: the start of the next note (past a long one in one key); at the
    /// last note, its end.
    pub fn next_note(&mut self) {
        match self.field_after(self.cur.sec, self.cur.idx) {
            Some((s, i)) => self.go(s, i, false),
            None => self.go(self.cur.sec, self.cur.idx, true),
        }
    }

    /// ⌥↑: the start of the note before; at the first, its start.
    pub fn prev_note(&mut self) {
        match self.field_before(self.cur.sec, self.cur.idx) {
            Some((s, i)) => self.go(s, i, false),
            None => self.go(self.cur.sec, self.cur.idx, false),
        }
    }

    pub fn doc_start(&mut self) {
        self.go(Sec::Next, 0, false);
    }

    pub fn doc_end(&mut self) {
        match self.note.log.len() {
            0 => self.cur = self.resume_point(),
            n => self.go(Sec::Log, n - 1, true),
        }
    }

    /// Tab: between Next and Log (when there's anything in it).
    pub fn switch_section(&mut self) {
        if self.cur.sec == Sec::Next && !self.note.log.is_empty() {
            self.go(Sec::Log, 0, true);
        } else {
            self.cur = self.resume_point();
            self.last = None;
        }
    }

    // ---- changing text -------------------------------------------------------

    /// Types text at the cursor. A newline acts like Enter; a tab becomes
    /// spaces (Tab itself moves between sections).
    pub fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let mut lines = text.split('\n');
        if let Some(first) = lines.next() {
            self.insert_plain(first);
        }
        for line in lines {
            self.enter();
            self.insert_plain(line);
        }
    }

    /// Pastes text into the note under the cursor, line breaks and all: a
    /// paste is one note, however many lines it has. Tabs become spaces,
    /// other control characters go, and so do line breaks at its end (text
    /// copied from a terminal usually ends with one). Undoes in one step.
    /// Returns how many lines it pasted.
    pub fn paste(&mut self, text: &str) -> usize {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let text: String = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
        let text = text.trim_end_matches('\n');
        if text.is_empty() {
            return 0;
        }
        self.checkpoint(Kind::Other);
        let Cur { sec, idx, col } = self.cur;
        self.list_mut(sec)[idx].text.insert_str(col, text);
        self.touch(sec, idx);
        self.cur.col += text.len();
        // Typing after a paste is a step of its own.
        self.last = None;
        text.matches('\n').count() + 1
    }

    fn insert_plain(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        if s.is_empty() {
            return;
        }
        self.checkpoint(Kind::Type);
        let Cur { sec, idx, col } = self.cur;
        self.list_mut(sec)[idx].text.insert_str(col, &s);
        self.touch(sec, idx);
        self.cur.col += s.len();
    }

    /// Enter: a new note below, taking the text after the cursor with it.
    /// From the log, a new note at the end of Next.
    pub fn enter(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        if sec == Sec::Log {
            return self.new_note();
        }
        self.checkpoint(Kind::Other);
        let rest = self.note.next[idx].text.split_off(col);
        if !rest.is_empty() {
            // The note above lost its tail: that's an edit.
            self.touch(Sec::Next, idx);
        }
        let added = (!rest.is_empty()).then(|| (self.clock)());
        self.note.next.insert(idx + 1, Item::new(rest, added));
        self.go(Sec::Next, idx + 1, false);
    }

    /// A new, empty note at the end of Next (or the empty one already there).
    pub fn new_note(&mut self) {
        let last = self.note.next.len() - 1;
        if self.note.next[last].text.is_empty() {
            self.go(Sec::Next, last, false);
            return;
        }
        self.checkpoint(Kind::Other);
        self.note.next.push(Item::default());
        self.go(Sec::Next, last + 1, false);
    }

    /// Adds a note from outside (a Session Note arriving while the note is
    /// open), at the end of Next. It undoes like any other change.
    pub fn add_item(&mut self, stamp: String, text: &str) {
        let text = text.replace(['\n', '\r'], " ").trim().to_string();
        if text.is_empty() {
            return;
        }
        self.checkpoint(Kind::Other);
        let item = Item::new(text, Some(stamp));
        let last = self.note.next.len() - 1;
        let typing_here = self.cur.sec == Sec::Next && self.cur.idx == last;
        if self.note.next[last].text.is_empty() && !typing_here {
            self.note.next[last] = item;
        } else if self.note.next[last].text.is_empty() {
            // Keep the empty note being typed into at the end.
            self.note.next.insert(last, item);
            self.cur.idx += 1;
        } else {
            self.note.next.push(item);
        }
    }

    /// ⌃T: done (into the log, on top) or, in the log, open again (back at
    /// the end of Next). The cursor stays where it was in the list.
    pub fn toggle_done(&mut self) -> bool {
        let Cur { sec, idx, .. } = self.cur;
        if self.cur_text().trim().is_empty() {
            return false;
        }
        self.checkpoint(Kind::Other);
        match sec {
            Sec::Next => {
                let mut item = self.note.next.remove(idx);
                item.done = Some((self.clock)());
                self.note.log.insert(0, item);
                self.ensure_shape();
            }
            Sec::Log => {
                let mut item = self.note.log.remove(idx);
                item.done = None;
                let last = self.note.next.len() - 1;
                if self.note.next[last].text.is_empty() {
                    self.note.next[last] = item;
                } else {
                    self.note.next.push(item);
                }
            }
        }
        self.cur.col = 0;
        self.clamp();
        self.cur.col = self.cur_text().len();
        true
    }

    fn remove(&mut self, sec: Sec, idx: usize) {
        self.list_mut(sec).remove(idx);
        self.ensure_shape();
    }

    pub fn backspace(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        if col > 0 {
            self.checkpoint(Kind::Delete);
            let start = prev_boundary(self.cur_text(), col);
            self.list_mut(sec)[idx].text.replace_range(start..col, "");
            self.touch(sec, idx);
            self.cur.col = start;
            return;
        }
        let empty = self.cur_text().is_empty();
        let before = self.field_before(sec, idx);
        if empty && (sec == Sec::Log || self.len(sec) > 1) {
            // An empty note: remove it.
            self.checkpoint(Kind::Other);
            self.remove(sec, idx);
            match before {
                Some((s, i)) => self.go(s, i.min(self.len(s) - 1), true),
                None => self.clamp(),
            }
            if self.cur.sec == Sec::Log && self.note.log.is_empty() {
                self.cur = self.resume_point();
            }
        } else if let Some((ps, pi)) = before.filter(|(s, _)| *s == sec && sec == Sec::Next) {
            // Join with the note above.
            self.checkpoint(Kind::Other);
            let text = std::mem::take(&mut self.note.next[idx].text);
            let join_at = self.text(ps, pi).len();
            self.note.next[pi].text.push_str(&text);
            self.touch(ps, pi);
            self.remove(sec, idx);
            self.cur = Cur { sec: ps, idx: pi, col: join_at };
        } else if let Some((ps, pi)) = before {
            self.go(ps, pi, true);
        }
    }

    pub fn delete(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        if col < self.cur_text().len() {
            self.checkpoint(Kind::Delete);
            let end = next_boundary(self.cur_text(), col);
            self.list_mut(sec)[idx].text.replace_range(col..end, "");
            self.touch(sec, idx);
        } else if sec == Sec::Next && idx + 1 < self.len(sec) {
            self.checkpoint(Kind::Other);
            let text = std::mem::take(&mut self.note.next[idx + 1].text);
            self.note.next[idx].text.push_str(&text);
            self.touch(sec, idx);
            self.remove(sec, idx + 1);
        }
    }

    pub fn delete_word_back(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        if col == 0 {
            return self.backspace();
        }
        self.checkpoint(Kind::Other);
        let start = word_left(self.cur_text(), col);
        self.list_mut(sec)[idx].text.replace_range(start..col, "");
        self.touch(sec, idx);
        self.cur.col = start;
    }

    /// ⌃U: delete to the start of the line.
    pub fn delete_to_start(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        let start = line_start(self.cur_text(), col);
        if col == start {
            return;
        }
        self.checkpoint(Kind::Other);
        self.list_mut(sec)[idx].text.replace_range(start..col, "");
        self.touch(sec, idx);
        self.cur.col = start;
    }

    /// ⌃X: delete the note under the cursor, whatever is in it. Undo brings
    /// it back. Next keeps an empty note to type into.
    pub fn delete_note(&mut self) -> bool {
        let Cur { sec, idx, .. } = self.cur;
        if sec == Sec::Next && self.note.next.len() == 1 && self.cur_text().is_empty() {
            return false;
        }
        self.checkpoint(Kind::Other);
        self.remove(sec, idx);
        if sec == Sec::Log && self.note.log.is_empty() {
            self.cur = self.resume_point();
        } else {
            self.cur = Cur { sec, idx: idx.min(self.len(sec) - 1), col: 0 };
        }
        true
    }

    /// ⌃K: delete to the end of the line (at a line's end, join the next
    /// one on); on an empty note, remove it.
    pub fn kill(&mut self) {
        let Cur { sec, idx, col } = self.cur;
        let end = line_end(self.cur_text(), col);
        if col < end {
            self.checkpoint(Kind::Other);
            self.list_mut(sec)[idx].text.replace_range(col..end, "");
            self.touch(sec, idx);
        } else if col < self.cur_text().len() {
            self.checkpoint(Kind::Other);
            self.list_mut(sec)[idx].text.replace_range(col..col + 1, "");
            self.touch(sec, idx);
        } else if self.cur_text().is_empty() && (sec == Sec::Log || self.len(sec) > 1) {
            self.checkpoint(Kind::Other);
            self.remove(sec, idx);
            self.clamp();
            self.cur.col = self.cur_text().len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::{canon, parse};

    fn clock() -> String {
        "2026-12-04 12:00:00".into()
    }

    fn ed(text: &str) -> Editor {
        Editor::with_clock(parse(text), clock)
    }

    fn texts(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.text.as_str()).collect()
    }

    #[test]
    fn a_new_note_starts_ready_to_type() {
        let e = ed("");
        assert_eq!(e.cur, Cur { sec: Sec::Next, idx: 0, col: 0 });
        assert_eq!(e.len(Sec::Next), 1);
        assert_eq!(e.len(Sec::Log), 0);
    }

    #[test]
    fn an_existing_note_resumes_at_the_end_of_next() {
        let e = ed("## Next\n- [ ] one\n- [ ] two\n");
        assert_eq!(e.cur, Cur { sec: Sec::Next, idx: 1, col: 3 });
    }

    #[test]
    fn typing_stamps_new_notes_and_enter_makes_more() {
        let mut e = ed("");
        e.insert("render view");
        e.enter();
        e.insert("wire Lua\nwrite README");
        let n = canon(e.note());
        assert_eq!(texts(&n.next), ["render view", "wire Lua", "write README"]);
        assert!(n.next.iter().all(|i| i.added.as_deref() == Some("2026-12-04 12:00:00")));
        assert!(n.next.iter().all(|i| i.edited.is_none()), "writing a note isn't editing it");
    }

    #[test]
    fn a_paste_is_one_note_and_undoes_in_one_step() {
        let mut e = ed("## Next\n- [ ] see:\n- [ ] other\n");
        e.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 4 });
        assert_eq!(e.paste(" first\r\nsecond\tx\u{7}\n\nlast\n\n"), 4, "line breaks at the end go");
        assert_eq!(e.text(Sec::Next, 0), "see: first\nsecond    x\n\nlast");
        assert_eq!(e.len(Sec::Next), 2, "no new notes");
        e.insert("!");
        assert!(e.undo(), "the typing after it is its own step");
        assert!(e.undo());
        assert_eq!(e.text(Sec::Next, 0), "see:");
    }

    #[test]
    fn line_keys_work_on_the_line_the_cursor_is_on() {
        let mut e = ed("");
        e.paste("one two\nthree four\nfive");
        e.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 13 }); // "three |four"
        e.home();
        assert_eq!(e.cur.col, 8);
        e.end();
        assert_eq!(e.cur.col, 18);
        e.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 14 });
        e.kill();
        assert_eq!(e.text(Sec::Next, 0), "one two\nthree \nfive");
        e.kill(); // at the line's end: joins the next line on
        assert_eq!(e.text(Sec::Next, 0), "one two\nthree five");
        e.delete_to_start();
        assert_eq!(e.text(Sec::Next, 0), "one two\nfive");
    }

    #[test]
    fn delete_note_removes_it_and_undo_brings_it_back() {
        let mut e = ed("## Next\n- [ ] a\n- [ ] b\n- [ ] c\n\n## Log\n- [x] d\n");
        e.set_cursor(Cur { sec: Sec::Next, idx: 1, col: 1 });
        assert!(e.delete_note());
        assert_eq!(texts(&e.note().next), ["a", "c"]);
        assert_eq!(e.cur, Cur { sec: Sec::Next, idx: 1, col: 0 }, "on the note that took its place");
        assert!(e.undo());
        assert_eq!(texts(&e.note().next), ["a", "b", "c"]);
        // The last done note: the cursor goes back to Next.
        e.set_cursor(Cur { sec: Sec::Log, idx: 0, col: 0 });
        assert!(e.delete_note());
        assert!(e.note().log.is_empty());
        assert_eq!(e.cur.sec, Sec::Next);
        // The only note left, emptied, then nothing left to delete.
        let mut e = ed("## Next\n- [ ] only\n");
        assert!(e.delete_note());
        assert_eq!(texts(&e.note().next), [""]);
        assert!(!e.delete_note());
    }

    #[test]
    fn note_jumps_skip_a_long_note_in_one_key() {
        let mut e = ed("## Next\n- [ ] a\n- [ ] b\n\n## Log\n- [x] c\n");
        e.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 1 });
        e.paste(&"x\n".repeat(500));
        e.next_note();
        assert_eq!(e.cur, Cur { sec: Sec::Next, idx: 1, col: 0 });
        e.next_note();
        assert_eq!(e.cur, Cur { sec: Sec::Log, idx: 0, col: 0 });
        e.next_note();
        assert_eq!(e.cur, Cur { sec: Sec::Log, idx: 0, col: 1 }, "the last note: its end");
        e.prev_note();
        e.prev_note();
        e.prev_note();
        assert_eq!(e.cur, Cur { sec: Sec::Next, idx: 0, col: 0 });
    }

    #[test]
    fn undo_keeps_a_memory_budget() {
        // One large paste, then a lot of typing: every step would keep a
        // copy of the pasted megabyte.
        let mut e = ed("");
        e.paste(&"y".repeat(1 << 20));
        for _ in 0..60 {
            e.break_run();
            e.insert("z");
        }
        let kept: usize = e.undo.iter().map(|(n, _)| text_bytes(n)).sum();
        assert!(kept <= UNDO_BYTES, "kept {kept} bytes");
        assert!(e.undo.len() >= 15, "but still plenty of steps: {}", e.undo.len());
        assert!(e.undo(), "recent steps still undo");
    }

    #[test]
    fn changing_an_old_note_marks_it_edited() {
        let mut e = ed("## Next\n- [ ] old note <!-- added 2026-12-01 09:00:00 -->\n");
        e.insert("!");
        assert_eq!(e.note().next[0].edited.as_deref(), Some("2026-12-04 12:00:00"));
        assert_eq!(e.note().next[0].added.as_deref(), Some("2026-12-01 09:00:00"));
    }

    #[test]
    fn done_moves_to_the_top_of_the_log_and_back() {
        let mut e = ed("## Next\n- [ ] a\n- [ ] b\n\n## Log\n- [x] older <!-- done 2026-12-01 09:00:00 -->\n");
        e.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 0 });
        assert!(e.toggle_done());
        assert_eq!(texts(&e.note().next), ["b"]);
        assert_eq!(texts(&e.note().log), ["a", "older"]);
        assert_eq!(e.note().log[0].done.as_deref(), Some("2026-12-04 12:00:00"));
        assert_eq!((e.cur.sec, e.cur_text()), (Sec::Next, "b"), "the cursor stays in Next");
        e.switch_section();
        assert!(e.toggle_done(), "reopen from the log");
        assert_eq!(texts(&e.note().next), ["b", "a"]);
        assert!(e.note().next[1].done.is_none());
        assert!(e.undo());
        assert_eq!(texts(&e.note().log), ["a", "older"]);
    }

    #[test]
    fn finishing_the_last_note_leaves_one_to_type_into() {
        let mut e = ed("## Next\n- [ ] only\n");
        assert!(e.toggle_done());
        assert_eq!(e.len(Sec::Next), 1);
        assert_eq!(e.cur_text(), "");
        assert!(!e.toggle_done(), "nothing to finish");
    }

    #[test]
    fn backspace_joins_and_removes() {
        let mut e = ed("## Next\n- [ ] ab\n- [ ] cd\n");
        e.home();
        e.backspace();
        assert_eq!(texts(&e.note().next), ["abcd"]);
        assert_eq!(e.cur.col, 2);
        e.enter();
        e.kill();
        e.backspace();
        assert_eq!(texts(&e.note().next), ["ab"]);
        e.home();
        e.backspace(); // first note: nothing above
        assert_eq!(texts(&e.note().next), ["ab"]);
    }

    #[test]
    fn deleting_the_last_log_note_returns_to_next() {
        let mut e = ed("## Next\n- [ ] a\n\n## Log\n- [x] x <!-- done 2026-12-01 09:00:00 -->\n");
        e.switch_section();
        e.home();
        e.kill(); // "x" -> ""
        e.backspace(); // the empty note goes
        assert_eq!(e.len(Sec::Log), 0);
        assert_eq!(e.cur.sec, Sec::Next);
    }

    #[test]
    fn multibyte_text_edits_by_grapheme() {
        let mut e = ed("## Next\n- [ ] café 👩‍💻\n");
        e.end();
        e.backspace();
        assert_eq!(e.cur_text(), "café ");
        e.left();
        e.left();
        e.delete();
        assert_eq!(e.cur_text(), "caf ");
    }

    #[test]
    fn notes_from_outside_go_at_the_end_without_moving_the_cursor() {
        let mut e = ed("## Next\n- [ ] one\n");
        e.home();
        e.add_item(clock(), "from the palette");
        assert_eq!(texts(&e.note().next), ["one", "from the palette"]);
        assert_eq!(e.cur_text(), "one");
        e.new_note(); // typing into an empty last note
        e.add_item(clock(), "another");
        assert_eq!(texts(&e.note().next), ["one", "from the palette", "another", ""]);
        assert_eq!(e.cur_text(), "", "still on the note being typed");
        e.add_item(clock(), "   ");
        assert_eq!(e.len(Sec::Next), 4, "blank text adds nothing");
    }

    #[test]
    fn undo_groups_typing_and_redo_restores() {
        let mut e = ed("");
        e.insert("hello");
        e.insert(" world");
        e.break_run();
        e.insert("!");
        assert!(e.undo());
        assert_eq!(e.cur_text(), "hello world");
        assert!(e.undo());
        assert_eq!(e.cur_text(), "");
        assert!(e.redo());
        assert_eq!(e.cur_text(), "hello world");
    }

    #[test]
    fn replace_keeps_the_cursor_on_its_note() {
        let mut e = ed("## Next\n- [ ] a\n- [ ] b\n");
        let mut merged = canon(e.note());
        merged.next.insert(0, Item::new("from elsewhere", Some(clock())));
        e.take_outside(merged);
        assert_eq!(e.cur_text(), "b");
    }

    #[test]
    fn undo_keeps_notes_that_arrived_from_outside() {
        // The review's case: edit a line, a Session Note lands, then ⌃Z.
        let mut e = ed("## Next\n- [ ] original line <!-- added 2026-12-01 09:00:00 -->\n");
        e.end();
        e.insert(" (edited)");
        let mut merged = canon(e.note());
        crate::note::add_item(&mut merged, "2026-12-04 12:01:00".into(), "independent quick note");
        e.take_outside(merged);
        assert!(e.undo());
        assert_eq!(texts(&e.note().next), ["original line", "independent quick note"]);
        assert!(e.redo());
        assert_eq!(texts(&e.note().next), ["original line (edited)", "independent quick note"]);
        // A note removed from outside stays removed through undo.
        let mut merged = canon(e.note());
        merged.next.pop();
        e.take_outside(merged);
        assert!(e.undo());
        assert_eq!(texts(&e.note().next), ["original line"]);
    }

    #[test]
    fn words() {
        assert_eq!(word_left("foo bar  baz", 12), 9);
        assert_eq!(word_left("foo bar", 4), 0);
        assert_eq!(word_right("foo bar", 0), 3);
        assert_eq!(word_right("foo bar", 3), 7);
    }
}
