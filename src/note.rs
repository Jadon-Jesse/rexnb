//! The note: a list of things to do next, and a log of what got done.
//!
//! ```text
//! # api-work                     the session's name (kept for reading only)
//!
//! ## Next                        notes, oldest first
//! - [ ] mock time.Now <!-- added 2026-12-04 14:02:11 -->
//! - [ ] ask Sam <!-- added 2026-12-04 14:05:00; edited 2026-12-04 15:10:02 -->
//!
//! ## Log                         done notes, most recently done first
//! - [x] repro with -count=50 <!-- added 2026-12-03 09:10:00; done 2026-12-04 14:02:40 -->
//! ```
//!
//! Every note keeps when it was added, last edited, and done, in a comment
//! that markdown renderers hide. The file reads well anywhere, and any
//! editor can change it. Parsing is forgiving: anything that fits nowhere
//! else becomes a note in Next, so no line is ever lost. Notes in the
//! earlier shape (a title, then Now, Next and Log) are read the same way:
//! Now's lines become notes, and Log's entries become done notes.

use std::sync::atomic::{AtomicI32, Ordering};

use chrono::{FixedOffset, Local, NaiveDateTime, Utc};

/// How times are written in the file. Minutes alone are read too.
pub const STAMP_FMT: &str = "%Y-%m-%d %H:%M:%S";
const MINUTE_FMT: &str = "%Y-%m-%d %H:%M";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    /// The session's name when the note was last saved. Not edited: the
    /// note pane sets it from Rex.
    pub name: String,
    pub next: Vec<Item>,
    pub log: Vec<Item>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    pub added: Option<String>,
    pub edited: Option<String>,
    /// When it was done; a note in the log always has one, unless the file
    /// was written without it.
    pub done: Option<String>,
}

impl Item {
    pub fn new(text: impl Into<String>, added: Option<String>) -> Self {
        Item { text: text.into(), added, ..Item::default() }
    }

    /// The time to show beside it: when it was done, else last edited,
    /// else added.
    pub fn shown_time(&self) -> Option<&str> {
        self.done.as_deref().or(self.edited.as_deref()).or(self.added.as_deref())
    }
}

/// The person's UTC offset in seconds, when it is known. A note pane runs
/// on the session's host, whose clock may be in another zone (a server on
/// UTC, say), so the Rex actions pass the offset of the device you're using
/// and times read as your own. `i32::MIN` means "the host's zone".
static UTC_OFFSET: AtomicI32 = AtomicI32::new(i32::MIN);

pub fn set_utc_offset(secs: Option<i32>) {
    let valid = secs.filter(|s| s.abs() <= 18 * 3600);
    UTC_OFFSET.store(valid.unwrap_or(i32::MIN), Ordering::Relaxed);
}

/// The offset set by `set_utc_offset`, to hand on to another rexnb process.
pub fn utc_offset() -> Option<i32> {
    Some(UTC_OFFSET.load(Ordering::Relaxed)).filter(|&s| s != i32::MIN)
}

/// The time now, in the person's zone.
pub fn now() -> NaiveDateTime {
    let secs = UTC_OFFSET.load(Ordering::Relaxed);
    match FixedOffset::east_opt(secs).filter(|_| secs != i32::MIN) {
        Some(zone) => Utc::now().with_timezone(&zone).naive_local(),
        None => Local::now().naive_local(),
    }
}

pub fn stamp_now() -> String {
    now().format(STAMP_FMT).to_string()
}

pub fn parse_stamp(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    NaiveDateTime::parse_from_str(s, STAMP_FMT).or_else(|_| NaiveDateTime::parse_from_str(s, MINUTE_FMT)).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Next,
    Log,
    /// The "## Now" of the earlier shape: its lines become notes.
    Legacy,
}

fn part_named(name: &str) -> Option<Part> {
    match name.trim().to_ascii_lowercase().as_str() {
        "next" | "next steps" | "notes" | "todo" | "to do" | "tasks" => Some(Part::Next),
        "log" | "done" | "history" | "journal" => Some(Part::Log),
        "now" | "context" | "where i am" => Some(Part::Legacy),
        _ => None,
    }
}

/// Strips a list bullet (`- `, `* `, `+ `), if there is one.
fn strip_bullet(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some(rest);
        }
    }
    if matches!(t, "-" | "*" | "+") {
        return Some("");
    }
    None
}

/// Splits the trailing `<!-- added …; edited …; done … -->` off a line.
fn split_times(body: &str) -> (&str, Option<&str>) {
    let trimmed = body.trim_end();
    if let Some(stripped) = trimmed.strip_suffix("-->")
        && let Some(at) = stripped.rfind("<!--")
    {
        return (&body[..at], Some(&stripped[at + 4..]));
    }
    (body, None)
}

/// One line of a list: its checkbox, text and times.
fn parse_item(line: &str, in_log: bool) -> (Item, bool) {
    let body = strip_bullet(line).unwrap_or(line.trim());
    let (mut done, mut body) = (in_log, body);
    for (mark, d) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
        if let Some(rest) = body.strip_prefix(mark) {
            done = d;
            body = rest;
            break;
        }
    }
    let (text, times) = split_times(body);
    let mut item = Item::new(text.trim(), None);
    if let Some(times) = times {
        for part in times.split(';') {
            let part = part.trim();
            let Some((key, value)) = part.split_once(' ') else { continue };
            let value = value.trim();
            if parse_stamp(value).is_none() {
                continue;
            }
            match key {
                "added" => item.added = Some(value.to_string()),
                "edited" => item.edited = Some(value.to_string()),
                "done" => item.done = Some(value.to_string()),
                _ => {}
            }
        }
    } else if in_log {
        // The earlier log: "- 2026-12-04 14:02 what happened".
        if let Some((stamp, rest)) = item.text.get(..16).zip(item.text.get(16..))
            && parse_stamp(stamp).is_some()
            && (rest.is_empty() || rest.starts_with(' '))
        {
            item = Item { text: rest.trim().to_string(), added: Some(format!("{stamp}:00")), ..Item::default() };
            item.done = item.added.clone();
        }
    }
    (item, done)
}

pub fn parse(text: &str) -> Note {
    let mut note = Note::default();
    let mut part = Part::Next;
    let mut named = false;
    let mut legacy = Vec::new();
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("## ") {
            if let Some(p) = part_named(name) {
                part = p;
                continue;
            }
            // Someone else's heading: keep it, as a note.
            note.next.push(Item::new(line.trim(), None));
            continue;
        }
        if !named && (line.starts_with("# ") || line == "#") {
            note.name = line[1..].trim().to_string();
            named = true;
            continue;
        }
        match part {
            Part::Legacy => legacy.push(Item::new(strip_bullet(line).unwrap_or(line).trim(), None)),
            Part::Next | Part::Log => {
                let (body, next) = with_continuation(&lines, at - 1);
                at = next;
                let (mut item, done) = parse_item(&body, part == Part::Log);
                if item.text.is_empty() {
                    continue;
                }
                if done {
                    // A done note belongs in the log, whatever the file says.
                    item.done = item.done.or_else(|| item.edited.clone()).or_else(|| item.added.clone());
                    note.log.push(item);
                } else {
                    item.done = None;
                    note.next.push(item);
                }
            }
        }
    }
    // Where you left off, from the earlier shape, goes first.
    note.next.splice(0..0, legacy);
    sort_log(&mut note.log);
    note
}

/// Most recently done first; notes without a time keep their order, last.
fn sort_log(log: &mut [Item]) {
    log.sort_by(|a, b| match (&a.done, &b.done) {
        (Some(x), Some(y)) => y.cmp(x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// How a note's second and later lines are indented in the file: under its
/// text, past "- [ ] ", the way Markdown continues a list item.
const CONTINUE: &str = "      ";

/// Whether a line continues the note above it: indented (by at least two
/// spaces, or a tab) and not blank.
fn continues(line: &str) -> bool {
    (line.starts_with("  ") || line.starts_with('\t')) && !line.trim().is_empty()
}

/// A continuation line without the indent that marks it as one. Indent
/// beyond that is the text's own (a pasted code block's, say), and stays.
fn dedent(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix('\t') {
        return rest;
    }
    let spaces = line.len() - line.trim_start_matches(' ').len();
    &line[spaces.min(CONTINUE.len())..]
}

/// The note that starts on `lines[first]`, with its further lines (indented
/// ones, and blank lines between them) joined on. Returns the note's text,
/// still with its bullet and times, and the index of the line after it.
fn with_continuation(lines: &[&str], first: usize) -> (String, usize) {
    let mut body = lines[first].to_string();
    let mut next = first + 1;
    loop {
        let mut k = next;
        while k < lines.len() && lines[k].trim().is_empty() {
            k += 1;
        }
        if k >= lines.len() || !continues(lines[k]) {
            return (body, next);
        }
        for _ in next..k {
            body.push('\n');
        }
        body.push('\n');
        body.push_str(dedent(lines[k]));
        next = k + 1;
    }
}

/// A note's text as the file keeps it: no trailing spaces on its lines, no
/// blank lines at its start or end, and none of its first line's leading
/// spaces. Lines between keep their own indent.
pub fn tidy(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = s.split('\n').map(str::trim_end).collect();
    let Some(first) = lines.iter().position(|l| !l.trim().is_empty()) else { return String::new() };
    let last = lines.iter().rposition(|l| !l.trim().is_empty()).unwrap_or(first);
    let mut out = lines[first].trim_start().to_string();
    for line in &lines[first + 1..=last] {
        out.push('\n');
        out.push_str(line);
    }
    out
}

/// A name, or a Session Note, is one line: newlines become spaces.
fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ").trim().to_string()
}

fn write_item(out: &mut String, item: &Item, done: bool) {
    out.push_str(if done { "- [x] " } else { "- [ ] " });
    // "<!--" in someone's text would end the line's text early on reading.
    let text = tidy(&item.text).replace("<!--", "<!−−");
    let mut lines = text.split('\n');
    out.push_str(lines.next().unwrap_or(""));
    for line in lines {
        out.push('\n');
        if !line.is_empty() {
            out.push_str(CONTINUE);
            out.push_str(line);
        }
    }
    let times: Vec<String> = [("added", &item.added), ("edited", &item.edited), ("done", &item.done)]
        .into_iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k} {v}")))
        .collect();
    if !times.is_empty() {
        out.push_str(" <!-- ");
        out.push_str(&times.join("; "));
        out.push_str(" -->");
    }
    out.push('\n');
}

pub fn serialize(note: &Note) -> String {
    let mut out = String::with_capacity(512);
    let name = one_line(&note.name);
    out.push('#');
    if !name.is_empty() {
        out.push(' ');
        out.push_str(&name);
    }
    out.push_str("\n\n## Next\n");
    for item in note.next.iter().filter(|i| !i.text.trim().is_empty()) {
        write_item(&mut out, item, false);
    }
    out.push_str("\n## Log\n");
    let mut log: Vec<&Item> = note.log.iter().filter(|i| !i.text.trim().is_empty()).collect();
    log.sort_by(|a, b| match (&a.done, &b.done) {
        (Some(x), Some(y)) => y.cmp(x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    for item in log {
        write_item(&mut out, item, true);
    }
    out
}

/// The note as it would read back from disk: empty notes dropped, the log
/// in order. Two notes that canon to the same value are the same note.
pub fn canon(note: &Note) -> Note {
    parse(&serialize(note))
}

/// Takes one matching entry, leaving any other copies available.
fn take_match(left: &mut [Option<&Item>], item: &Item) -> bool {
    if let Some(slot) = left.iter_mut().find(|slot| slot.is_some_and(|x| x == item)) {
        *slot = None;
        true
    } else {
        false
    }
}

/// The items of a that b doesn't have, counting repeats.
fn minus(a: &[Item], b: &[Item]) -> Vec<Item> {
    let mut left: Vec<_> = b.iter().map(Some).collect();
    a.iter().filter(|item| !take_match(&mut left, item)).cloned().collect()
}

#[derive(Default)]
struct ListChanges {
    removed: Vec<Item>,
    added: Vec<Item>,
}

impl ListChanges {
    fn between(base: &[Item], remote: &[Item]) -> Self {
        if base == remote {
            return Self::default();
        }
        Self { removed: minus(base, remote), added: minus(remote, base) }
    }

    fn apply(&self, local: &mut Vec<Item>) {
        if !self.removed.is_empty() {
            let mut left: Vec<_> = self.removed.iter().map(Some).collect();
            local.retain(|item| !take_match(&mut left, item));
        }
        if !self.added.is_empty() {
            let fresh = minus(&self.added, local);
            local.extend(fresh);
        }
    }
}

fn merge_list(base: &[Item], local: &[Item], remote: &[Item]) -> Vec<Item> {
    let mut out = local.to_vec();
    ListChanges::between(base, remote).apply(&mut out);
    out
}

/// A three-way merge of two edits of one note. `base` is the version both
/// started from. Notes added, done or removed on either side all carry
/// through, so a note added from the palette while you type is never lost.
/// The same note changed on both sides keeps `local`'s change.
pub fn merge(base: &Note, local: &Note, remote: &Note) -> Note {
    if local == base {
        return remote.clone();
    }
    if remote == base || remote == local {
        return local.clone();
    }
    let name = if local.name == base.name { remote.name.clone() } else { local.name.clone() };
    let next = merge_list(&base.next, &local.next, &remote.next);
    let mut log = merge_list(&base.log, &local.log, &remote.log);
    sort_log(&mut log);
    Note { name, next, log }
}

/// Applies the same outside change to every undo or redo snapshot. Calculate
/// the two list differences once and keep the unchanged items in place.
pub fn rebase_history<'a>(base: &Note, remote: &Note, snapshots: impl Iterator<Item = &'a mut Note>) {
    let mut snapshots = snapshots.peekable();
    if snapshots.peek().is_none() || remote == base {
        return;
    }
    let next = ListChanges::between(&base.next, &remote.next);
    let log = ListChanges::between(&base.log, &remote.log);
    for snapshot in snapshots {
        if snapshot == base {
            snapshot.clone_from(remote);
        } else if snapshot != remote {
            if snapshot.name == base.name {
                snapshot.name.clone_from(&remote.name);
            }
            next.apply(&mut snapshot.next);
            log.apply(&mut snapshot.log);
            sort_log(&mut snapshot.log);
        }
    }
}

/// Gives the times the note pane would have given to changes made outside
/// it (in your own editor): `now` as the added time of a new note, the
/// edited time of a changed one, and the done time of one newly ticked.
/// `base` is the note as it was before the changes.
pub fn stamp_changes(base: &Note, edited: &mut Note, now: &str) {
    let known =
        |added: &Option<String>| added.is_some() && base.next.iter().chain(&base.log).any(|i| i.added == *added);
    for item in &mut edited.next {
        if base.next.contains(item) {
            continue;
        }
        if item.added.is_none() {
            item.added = Some(now.to_string());
        } else if known(&item.added) && !base.log.iter().any(|i| i.added == item.added && i.text == item.text) {
            item.edited = Some(now.to_string());
        }
    }
    for item in &mut edited.log {
        if base.log.contains(item) {
            continue;
        }
        let was_open = base.next.iter().any(|i| i.added.is_some() && i.added == item.added);
        if item.added.is_none() {
            item.added = Some(now.to_string());
            item.done = Some(now.to_string());
        } else if was_open {
            // Ticked in the editor: done now, not when it was written.
            if base.next.iter().any(|i| i.added == item.added && i.text != item.text) {
                item.edited = Some(now.to_string());
            }
            item.done = Some(now.to_string());
        } else if known(&item.added) {
            item.edited = Some(now.to_string());
        }
    }
}

/// Adds a note to the end of Next.
pub fn add_item(note: &mut Note, stamp: String, text: &str) {
    note.next.push(Item::new(one_line(text), Some(stamp)));
}

impl Note {
    pub fn open_count(&self) -> usize {
        self.next.iter().filter(|i| !i.text.trim().is_empty()).count()
    }
    pub fn done_count(&self) -> usize {
        self.log.iter().filter(|i| !i.text.trim().is_empty()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# api-work\n\n## Next\n- [ ] mock time.Now <!-- added 2026-12-04 14:02:11 -->\n- [ ] ask Sam <!-- added 2026-12-04 14:05:00; edited 2026-12-04 15:10:02 -->\n\n## Log\n- [x] found the race <!-- added 2026-12-04 09:00:00; done 2026-12-04 16:00:00 -->\n- [x] repro with -count=50 <!-- added 2026-12-03 09:10:00; done 2026-12-04 14:02:40 -->\n";

    #[test]
    fn round_trips_exactly() {
        let note = parse(SAMPLE);
        assert_eq!(note.name, "api-work");
        assert_eq!(note.next.len(), 2);
        assert_eq!(note.next[1].edited.as_deref(), Some("2026-12-04 15:10:02"));
        assert_eq!(note.log[0].text, "found the race");
        assert_eq!(note.log[1].done.as_deref(), Some("2026-12-04 14:02:40"));
        assert_eq!(serialize(&note), SAMPLE);
    }

    #[test]
    fn a_note_of_several_lines_is_kept_as_one_note() {
        let mut note = Note::default();
        let text = "pasted log:\nerror: boom\n\n    at main.rs:12\n<!-- not a comment -->";
        note.next.push(Item::new(text, Some("2026-12-04 10:00:00".into())));
        note.next.push(Item::new("after", None));
        let out = serialize(&note);
        assert_eq!(
            out,
            "#\n\n## Next\n- [ ] pasted log:\n      error: boom\n\n          at main.rs:12\n      <!−− not a comment -->"
                .to_string()
                + " <!-- added 2026-12-04 10:00:00 -->\n- [ ] after\n\n## Log\n"
        );
        let back = parse(&out);
        assert_eq!(back.next.len(), 2);
        assert_eq!(back.next[0].text, "pasted log:\nerror: boom\n\n    at main.rs:12\n<!−− not a comment -->");
        assert_eq!(back.next[0].added.as_deref(), Some("2026-12-04 10:00:00"));
        assert_eq!(back.next[1].text, "after");
        assert_eq!(canon(&back), back, "reading what it wrote changes nothing");
    }

    #[test]
    fn a_long_note_tidies_its_edges_but_not_its_middle() {
        assert_eq!(tidy("\n\n  first  \n  second  \n\n\n"), "first\n  second");
        assert_eq!(tidy(" \n \n"), "");
        // An editor that trims the spaces off blank lines changes nothing.
        let written = "## Next\n- [ ] a\n\n      b\n- [ ] c\n";
        let note = parse(written);
        assert_eq!(note.next.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["a\n\nb", "c"]);
        // A blank line then an unindented line ends the note.
        let note = parse("## Next\n- [ ] a\n\nloose line\n");
        assert_eq!(note.next.len(), 2);
    }

    #[test]
    fn reads_notes_that_carry_metadata_it_doesnt_use() {
        // Earlier versions kept the tab a note came from; it is read past,
        // and the note is otherwise unchanged.
        let note = parse("## Next\n- [ ] x <!-- added 2026-12-04 10:00:00; tab api -->\n");
        assert_eq!(note.next[0], Item::new("x", Some("2026-12-04 10:00:00".into())));
        assert_eq!(serialize(&note), "#\n\n## Next\n- [ ] x <!-- added 2026-12-04 10:00:00 -->\n\n## Log\n");
    }

    #[test]
    fn empty_note_has_both_parts() {
        let text = serialize(&Note::default());
        assert_eq!(text, "#\n\n## Next\n\n## Log\n");
        assert_eq!(parse(&text), Note::default());
    }

    #[test]
    fn reads_the_earlier_shape_without_losing_a_line() {
        let old = "# rex note\n\n## Now\nwhere I left off\n\n## Next\n- [x] finished thing\n- [ ] open thing\n\n## Log\n- 2026-12-04 14:02 a jot\n- no time here\n";
        let note = parse(old);
        assert_eq!(note.name, "rex note");
        let next: Vec<_> = note.next.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(next, ["where I left off", "open thing"]);
        let log: Vec<_> = note.log.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(log, ["a jot", "finished thing", "no time here"]);
        assert_eq!(note.log[0].done.as_deref(), Some("2026-12-04 14:02:00"));
    }

    #[test]
    fn done_and_open_go_where_they_belong() {
        let note = parse("## Next\n- [x] done here <!-- done 2026-12-04 10:00:00 -->\n\n## Log\n- [ ] reopened\n");
        assert_eq!(note.next[0].text, "reopened");
        assert_eq!(note.log[0].text, "done here");
        assert!(note.next[0].done.is_none());
    }

    #[test]
    fn keeps_foreign_text_and_bad_times() {
        let note = parse("stray line\n## Ideas\n- [ ] thing <!-- added yesterday -->\n");
        let next: Vec<_> = note.next.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(next, ["stray line", "## Ideas", "thing"]);
        assert!(note.next[2].added.is_none(), "a time that isn't one is ignored");
    }

    #[test]
    fn comment_markers_in_text_survive() {
        let mut note = Note::default();
        add_item(&mut note, "2026-12-04 10:00:00".into(), "use <!-- in html --> files");
        let back = parse(&serialize(&note));
        assert_eq!(back.next[0].added.as_deref(), Some("2026-12-04 10:00:00"));
        assert!(back.next[0].text.starts_with("use <!−− in html"));
    }

    #[test]
    fn handles_crlf_and_multibyte() {
        let note = parse("# Café ☕\r\n\r\n## Next\r\n- [ ] naïve — ok\r\n");
        assert_eq!(note.name, "Café ☕");
        assert_eq!(note.next[0].text, "naïve — ok");
    }

    #[test]
    fn stamps_follow_the_offset_given() {
        set_utc_offset(Some(0));
        let utc = now();
        set_utc_offset(Some(2 * 3600));
        let plus_two = now();
        set_utc_offset(Some(99 * 3600)); // nonsense: the host's zone
        set_utc_offset(None);
        let diff = (plus_two - utc).num_minutes();
        assert!((119..=121).contains(&diff), "{diff}");
        assert!(parse_stamp(&stamp_now()).is_some());
    }

    #[test]
    fn merge_keeps_notes_added_elsewhere_and_done_moves() {
        let base = parse(SAMPLE);
        let mut local = base.clone();
        local.next[0].text = "mock time.Now in refresh_test".into();
        let mut remote = base.clone();
        add_item(&mut remote, "2026-12-04 17:00:00".into(), "from the palette");
        // Elsewhere, "ask Sam" was done.
        let mut asked = remote.next.remove(1);
        asked.done = Some("2026-12-04 17:01:00".into());
        remote.log.push(asked);

        let merged = merge(&base, &local, &remote);
        let next: Vec<_> = merged.next.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(next, ["mock time.Now in refresh_test", "from the palette"]);
        assert_eq!(merged.log[0].text, "ask Sam", "the most recently done is on top");
        assert_eq!(merged.log.len(), 3);
    }

    /// A note with `n` notes, some done, from a simple seeded sequence.
    fn sample(n: usize, seed: u64) -> Note {
        let mut x = seed;
        let mut next = || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            x >> 33
        };
        let mut note = Note { name: "s".into(), ..Note::default() };
        for i in 0..n {
            let mut item = Item::new(
                format!("note {}", next() % (n as u64 / 2 + 1)),
                Some(format!("2026-12-04 10:{:02}:{:02}", i / 60 % 60, i % 60)),
            );
            if next() % 4 == 0 {
                item.done = item.added.clone();
                note.log.push(item);
            } else {
                note.next.push(item);
            }
        }
        sort_log(&mut note.log);
        note
    }

    #[test]
    fn rebasing_history_matches_merging_each_snapshot() {
        for seed in 0..40 {
            let base = sample(30, seed);
            let mut remote = base.clone();
            remote.next.retain(|i| !i.text.ends_with('3'));
            add_item(&mut remote, "2026-12-05 09:00:00".into(), "from outside");
            let mut moved = remote.next.remove(0);
            moved.done = Some("2026-12-05 09:01:00".into());
            remote.log.push(moved);
            sort_log(&mut remote.log);
            let mut snapshots: Vec<Note> = (0..6).map(|k| sample(30, seed * 7 + k)).collect();
            snapshots.push(base.clone());
            snapshots.push(remote.clone());
            let expected: Vec<Note> = snapshots.iter().map(|s| merge(&base, s, &remote)).collect();
            rebase_history(&base, &remote, snapshots.iter_mut());
            assert_eq!(snapshots, expected, "seed {seed}");
        }
    }

    #[test]
    #[ignore = "timing: run with --release -- --ignored --nocapture"]
    fn rebase_history_timing() {
        let base = sample(1200, 1);
        let mut remote = base.clone();
        add_item(&mut remote, "2026-12-05 09:00:00".into(), "from outside");
        let mut snapshots: Vec<Note> = (0..400).map(|_| base.clone()).collect();
        for (k, s) in snapshots.iter_mut().enumerate() {
            s.next[k % 900].text.push('!');
        }
        let started = std::time::Instant::now();
        rebase_history(&base, &remote, snapshots.iter_mut());
        println!("rebase 1200 notes x 400 undo steps: {:?}", started.elapsed());
        let started = std::time::Instant::now();
        for s in snapshots.iter_mut() {
            *s = merge(&base, s, &remote);
        }
        println!("merge per snapshot (the old way):   {:?}", started.elapsed());
    }

    #[test]
    fn merge_is_identity_when_one_side_is_unchanged() {
        let base = parse(SAMPLE);
        let mut other = base.clone();
        other.next.pop();
        assert_eq!(merge(&base, &base, &other), other);
        assert_eq!(merge(&base, &other, &base), other);
    }

    #[test]
    fn changes_made_in_your_editor_get_their_times() {
        let base = parse(
            "## Next\n- [ ] keep <!-- added 2026-12-01 09:00:00 -->\n- [ ] change me <!-- added 2026-12-01 09:01:00 -->\n- [ ] tick me <!-- added 2026-12-01 09:02:00 -->\n",
        );
        let mut edited = parse(
            "## Next\n- [ ] keep <!-- added 2026-12-01 09:00:00 -->\n- [ ] changed <!-- added 2026-12-01 09:01:00 -->\n- [ ] brand new\n\n## Log\n- [x] tick me <!-- added 2026-12-01 09:02:00 -->\n",
        );
        stamp_changes(&base, &mut edited, "2026-12-08 12:00:00");
        let now = Some("2026-12-08 12:00:00".to_string());
        assert_eq!(edited.next[0], base.next[0], "untouched notes keep their times");
        assert_eq!(edited.next[1].edited, now);
        assert_eq!(edited.next[2].added, now);
        assert_eq!(edited.log[0].done, now, "done when ticked, not when written");
        assert_eq!(edited.log[0].edited, None);
    }
}
