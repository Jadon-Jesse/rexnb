//! How a note looks. Every note is laid out on the same grid, so the eye
//! learns where things are:
//!
//! ```text
//!   ◆ api-work                                        edited 3d ago   the session
//!   ~/src/api · feat/auth                                             where you were
//!   ──────────────────────────────────────────────────────────
//!   N E X T                                                 2 open
//!   ○ mock time.Now in refresh_test                   Dec 04 14:02    notes, and when
//!   ○ ask Sam about skew                              Dec 04 15:10    each last changed
//!
//!   L O G                                                   1 done
//!   ✓ repro with -count=50                            Dec 04 14:02    done, and when
//!   ──────────────────────────────────────────────────────────
//!   added Dec 04 14:05 · edited Dec 04 15:10     ⌃T done  ⏎ new  esc hide
//! ```
//!
//! The session and the status line are pinned; the notes scroll between
//! them. Section labels are spaced capitals, lit when the cursor is in them;
//! a thin bar in the margin marks the note being edited, and the status line
//! tells its times. Saving is never shown: it happens by itself, and only a
//! failure appears.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use chrono::NaiveDate;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::editor::{Cur, Editor, Sec};
use crate::note;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg: Color,
    pub fg: Color,
    pub muted: Color,
    pub dim: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub err: Color,
}

const fn hex(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Ink: a deep blue-black with a mint signal colour.
pub const INK: Theme = Theme {
    bg: hex(0x0F1115),
    fg: hex(0xE6E8EE),
    muted: hex(0x8B92A3),
    dim: hex(0x596070),
    faint: hex(0x252A34),
    accent: hex(0x6EE7B7),
    accent_soft: hex(0x3E8E75),
    err: hex(0xF87171),
};

/// Paper: warm white with a deep green signal colour.
pub const PAPER: Theme = Theme {
    bg: hex(0xFAFAF7),
    fg: hex(0x1E2128),
    muted: hex(0x6B7280),
    dim: hex(0xA3A8B3),
    faint: hex(0xE4E5E9),
    accent: hex(0x0E9F6E),
    accent_soft: hex(0x6BBFA0),
    err: hex(0xDC2626),
};

pub fn theme(name: &str) -> Theme {
    match name {
        "light" | "paper" => PAPER,
        _ => INK,
    }
}

// ---- layout ------------------------------------------------------------------

/// Glyph column, from the left of the content area; text starts after it.
const GLYPH_X: u16 = 0;
const TEXT_X: u16 = 2;
/// The gap between a note's text and its time.
const TIME_GAP: u16 = 2;
/// Below this content width, times shrink to five columns; below the
/// second, they go.
const WIDE_TIMES: u16 = 44;
const ANY_TIMES: u16 = 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Blank,
    Header(Sec),
    Item(Sec),
    /// The rest of a long note, folded away while the cursor is elsewhere:
    /// how many rows it would take.
    More(Sec, usize),
    /// The empty log's placeholder.
    LogEmpty,
}

/// A note longer than this many rows is folded while the cursor is
/// elsewhere, down to its first `FOLDED_ROWS` rows and a "… more" row.
const FOLD_OVER: usize = 3;
const FOLDED_ROWS: usize = 2;

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: Kind,
    /// The note this row shows part of.
    pub field: Option<(Sec, usize)>,
    /// The byte range of the note's text on this row.
    pub start: usize,
    pub end: usize,
    /// Where the text starts, from the left of the content area.
    pub x: u16,
    /// Whether this is the note's first row (which carries its glyph and time).
    pub first: bool,
    /// Whether this row shows a placeholder instead of text.
    pub placeholder: bool,
    /// Whether the row ends where a line of the note ends (at a line break,
    /// or the end of the note), rather than where wrapping broke it.
    pub hard: bool,
}

pub struct Layout {
    pub rows: Vec<Row>,
    /// The width of the time column (0 when there is no room for one).
    pub time_w: u16,
}

/// Splits `s` into rows at most `width` columns wide: at its line breaks,
/// and within a line at spaces where it can and anywhere when a word is too
/// long. Returns byte ranges, without the line breaks. Spaces at the end of
/// a row may run past `width`: they are invisible.
pub fn wrap(s: &str, width: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut offset = 0;
    for line in s.split('\n') {
        out.extend(wrap_line(line, width).into_iter().map(|(a, b)| (offset + a, offset + b)));
        offset += line.len() + 1;
    }
    out
}

/// Wrapping a long note costs more than hashing it, so a note this long is
/// wrapped once per width and remembered.
const REMEMBER_FROM: usize = 4096;

/// A note's rows, as byte ranges.
type Rows = Rc<Vec<(usize, usize)>>;
/// What a note's rows were worked out for: its text's hash and length, and
/// the width.
type WrapKey = (u64, usize, usize);

thread_local! {
    static WRAPPED: RefCell<HashMap<WrapKey, Rows>> = RefCell::new(HashMap::new());
}

fn wrapped(s: &str, width: usize) -> Rows {
    if s.len() < REMEMBER_FROM {
        return Rc::new(wrap(s, width));
    }
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    let key = (h.finish(), s.len(), width);
    WRAPPED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(rows) = cache.get(&key) {
            return rows.clone();
        }
        if cache.len() >= 64 {
            cache.clear();
        }
        let rows = Rc::new(wrap(s, width));
        cache.insert(key, rows.clone());
        rows
    })
}

fn wrap_line(s: &str, width: usize) -> Vec<(usize, usize)> {
    let width = width.max(1);
    let mut out = Vec::new();
    let (mut start, mut w, mut brk) = (0usize, 0usize, None::<usize>);
    for (i, g) in s.grapheme_indices(true) {
        if g == " " {
            w += 1;
            brk = Some(i + 1);
            continue;
        }
        let gw = g.width();
        while w + gw > width && i > start {
            let cut = match brk {
                Some(b) if b > start && b <= i => b,
                _ => i,
            };
            out.push((start, cut));
            start = cut;
            brk = None;
            w = s[start..i].width();
        }
        w += gw;
    }
    out.push((start, s.len()));
    out
}

/// `s` cut to `max` columns, with an ellipsis when it had to be cut.
fn fit(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    for g in s.graphemes(true) {
        if out.width() + g.width() + 1 > max {
            break;
        }
        out.push_str(g);
    }
    out.push('…');
    out
}

/// The room left for a note's text beside the time column.
fn text_width(width: u16, time_w: u16) -> u16 {
    width.saturating_sub(TEXT_X + if time_w > 0 { time_w + TIME_GAP } else { 0 })
}

pub fn layout(ed: &Editor, width: u16) -> Layout {
    let time_w: u16 = match width {
        w if w >= WIDE_TIMES => 12,
        w if w >= ANY_TIMES => 5,
        _ => 0,
    };
    let text_w = text_width(width, time_w).max(4);
    let mut rows = Vec::new();
    let blank = |kind| Row { kind, field: None, start: 0, end: 0, x: 0, first: true, placeholder: false, hard: true };
    let focus = (ed.cur.sec, ed.cur.idx);

    for sec in [Sec::Next, Sec::Log] {
        rows.push(blank(Kind::Header(sec)));
        let len = ed.len(sec);
        if len == 0 {
            rows.push(blank(Kind::LogEmpty));
        }
        for idx in 0..len {
            let text = ed.text(sec, idx);
            let placeholder = text.is_empty() && len == 1;
            let ranges = wrapped(text, text_w as usize);
            let fold = (sec, idx) != focus && ranges.len() > FOLD_OVER;
            let shown = if fold { FOLDED_ROWS } else { ranges.len() };
            for (n, &(start, end)) in ranges.iter().take(shown).enumerate() {
                rows.push(Row {
                    kind: Kind::Item(sec),
                    field: Some((sec, idx)),
                    start,
                    end,
                    x: TEXT_X,
                    first: n == 0,
                    placeholder,
                    hard: end == text.len() || text.as_bytes()[end] == b'\n',
                });
            }
            if fold {
                // Moving onto it, or clicking it, puts the cursor where the
                // folded part starts, and the note opens out.
                let at = ranges[shown].0;
                rows.push(Row {
                    kind: Kind::More(sec, ranges.len() - shown),
                    field: Some((sec, idx)),
                    start: at,
                    end: at,
                    x: TEXT_X,
                    first: false,
                    placeholder: false,
                    hard: false,
                });
            }
        }
        rows.push(blank(Kind::Blank));
    }
    Layout { rows, time_w }
}

impl Layout {
    /// Whether the note is folded in this layout.
    pub fn folded(&self, sec: Sec, idx: usize) -> bool {
        self.rows.iter().any(|r| matches!(r.kind, Kind::More(..)) && r.field == Some((sec, idx)))
    }

    /// The note's last row.
    pub fn last_row_of(&self, sec: Sec, idx: usize) -> Option<usize> {
        self.rows.iter().rposition(|r| r.field == Some((sec, idx)))
    }

    /// The row and column (in the content area) of the cursor.
    pub fn locate(&self, ed: &Editor, cur: Cur) -> Option<(usize, u16)> {
        for (ri, row) in self.rows.iter().enumerate() {
            if row.field != Some((cur.sec, cur.idx)) {
                continue;
            }
            let fits = cur.col < row.end || (cur.col == row.end && row.hard);
            if cur.col >= row.start && fits {
                let text = ed.text(cur.sec, cur.idx);
                return Some((ri, row.x + text[row.start..cur.col].width() as u16));
            }
        }
        None
    }

    /// The cursor position for a click (or a vertical move) at row `ri`,
    /// column `x` of the content area, moving to the nearest note's row.
    pub fn hit(&self, ed: &Editor, ri: usize, x: u16) -> Option<Cur> {
        let ri = ri.min(self.rows.len().saturating_sub(1));
        let row_at = (ri..self.rows.len()).chain((0..ri).rev()).find(|&i| self.rows[i].field.is_some())?;
        let row = &self.rows[row_at];
        let (sec, idx) = row.field?;
        let text = ed.text(sec, idx);
        let target = x.saturating_sub(row.x) as usize;
        let mut acc = 0;
        let mut col = row.end;
        for (i, g) in text[row.start..row.end].grapheme_indices(true) {
            let gw = g.width();
            if acc + gw > target {
                col = row.start + i;
                break;
            }
            acc += gw;
        }
        if col == row.end && !row.hard && row.end > row.start {
            // The end of a wrapped row is the start of the next one: stay on this row.
            col = text[..row.end].grapheme_indices(true).next_back().map_or(row.start, |(i, _)| i);
        }
        Some(Cur { sec, idx, col })
    }

    /// The position `delta` note rows up (negative) or down from the
    /// cursor, keeping to column `goal`.
    pub fn vertical(&self, ed: &Editor, delta: isize, goal: u16) -> Option<Cur> {
        let (mut ri, _) = self.locate(ed, ed.cur)?;
        let mut moved = 0;
        while moved < delta.unsigned_abs() {
            let next = if delta < 0 {
                (0..ri).rev().find(|&i| self.rows[i].field.is_some())
            } else {
                (ri + 1..self.rows.len()).find(|&i| self.rows[i].field.is_some())
            };
            match next {
                Some(n) => ri = n,
                None => break,
            }
            moved += 1;
        }
        if moved == 0 {
            return None;
        }
        self.hit(ed, ri, goal)
    }
}

// ---- drawing --------------------------------------------------------------------

/// What the status line says besides the note's times: nothing, a passing
/// remark, or a failure that stays until it's fixed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Quiet,
    Info(String),
    Error(String),
}

pub struct Frame<'a> {
    pub ed: &'a Editor,
    pub theme: &'a Theme,
    /// The session's name, and the short ID that tells it apart from
    /// another session with the same name.
    pub name: &'a str,
    pub short: Option<&'a str>,
    pub place: &'a str,
    pub edited: &'a str,
    pub status: &'a Status,
    pub scroll: &'a mut usize,
    pub follow: bool,
}

/// Where the body (the scrolling part) sits, for mouse hit tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geometry {
    pub body: Rect,
    pub pad: u16,
}

pub fn geometry(area: Rect) -> (Geometry, bool) {
    let compact = area.height < 14;
    let pad = if area.width >= 40 { 2 } else { 1 };
    let top_pad = u16::from(area.height >= 18);
    // Name, place and rule; compact: name and rule.
    let top = top_pad + if compact { 2 } else { 4 };
    let bottom = if compact { 1 } else { 2 };
    let body = Rect {
        x: area.x + pad,
        y: area.y + top,
        width: area.width.saturating_sub(pad * 2),
        height: area.height.saturating_sub(top + bottom),
    };
    (Geometry { body, pad }, compact)
}

fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, max: u16, style: Style) -> u16 {
    if max == 0 {
        return x;
    }
    buf.set_stringn(x, y, s, max as usize, style).0
}

fn spaced(label: &str) -> String {
    let mut out = String::new();
    for (i, c) in label.chars().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// A time for display: `Dec 04 14:02` (wide), or `14:02` today and `12-04`
/// before (narrow); and whether it is today.
fn show_time(stamp: &str, wide: bool, today: NaiveDate) -> Option<(String, bool)> {
    let t = note::parse_stamp(stamp)?;
    let is_today = t.date() == today;
    let s = if wide {
        t.format("%b %d %H:%M").to_string()
    } else if is_today {
        t.format("%H:%M").to_string()
    } else {
        t.format("%m-%d").to_string()
    };
    Some((s, is_today))
}

/// What the status line says about the note under the cursor.
fn details(ed: &Editor) -> String {
    let item = ed.item(ed.cur.sec, ed.cur.idx);
    let today = note::now().date();
    let time = |s: &Option<String>| s.as_deref().and_then(|s| show_time(s, true, today)).map(|(t, _)| t);
    let mut parts = Vec::new();
    if let Some(t) = time(&item.done) {
        parts.push(format!("done {t}"));
    }
    if let Some(t) = time(&item.added) {
        parts.push(format!("added {t}"));
    }
    if let Some(t) = time(&item.edited) {
        parts.push(format!("edited {t}"));
    }
    if parts.is_empty() {
        return if item.text.is_empty() { "new note".into() } else { String::new() };
    }
    parts.join(" · ")
}

/// Draws the note; returns where the terminal cursor goes, if it shows.
pub fn draw(area: Rect, buf: &mut Buffer, f: Frame) -> (Option<Position>, Geometry, Layout) {
    let t = f.theme;
    let base = Style::default().fg(t.fg).bg(t.bg);
    buf.set_style(area, base);
    let (geo, compact) = geometry(area);
    let body = geo.body;
    let lay = layout(f.ed, body.width);
    if area.width < 24 || area.height < 7 || body.height == 0 {
        put(buf, area.x, area.y, "rexnb: too small", area.width, base.fg(t.muted));
        return (None, geo, lay);
    }
    let w = body.width;
    let x0 = body.x;
    let muted = base.fg(t.muted);
    let today = note::now().date();

    // The session, pinned at the top.
    let mut y = area.y + u16::from(area.height >= 18);
    let right = f.edited;
    let right_w = right.width() as u16;
    let mut x = put(buf, x0, y, "◆ ", w, base.fg(t.accent));
    let name_max = w.saturating_sub(x - x0 + right_w + 2);
    // A long name gives way before the short ID after it, which is what tells
    // two sessions with the same name apart.
    let suffix = f.short.map(|s| format!(" · {s}")).unwrap_or_default();
    let suffix_w = (suffix.width() as u16).min(name_max);
    let room = name_max - suffix_w;
    let name = if f.name.width() as u16 > room { fit(f.name, room as usize) } else { f.name.to_string() };
    x = put(buf, x, y, &name, room, base.add_modifier(Modifier::BOLD));
    if !suffix.is_empty() {
        put(buf, x, y, &suffix, suffix_w, base.fg(t.dim));
    }
    if right_w + 4 < w {
        put(buf, x0 + w - right_w, y, right, right_w, muted);
    }
    y += 1;
    if !compact {
        if f.place.is_empty() {
            put(buf, x0, y, "no folder yet", w, base.fg(t.dim));
        } else {
            put(buf, x0, y, f.place, w, muted);
        }
        y += 1;
    }
    put(buf, x0, y, &"─".repeat(w as usize), w, base.fg(t.faint));

    // The notes, scrolled to keep the cursor in view.
    let cursor = lay.locate(f.ed, f.ed.cur);
    let height = body.height as usize;
    if f.follow
        && let Some((ri, _)) = cursor
    {
        let margin = if height > 8 { 2 } else { 0 };
        if ri < *f.scroll + margin {
            *f.scroll = ri.saturating_sub(margin);
        } else if ri + margin >= *f.scroll + height {
            *f.scroll = ri + margin + 1 - height;
        }
    }
    let max_scroll = lay.rows.len().saturating_sub(height);
    *f.scroll = (*f.scroll).min(max_scroll);

    let wide = lay.time_w == 12;
    let active = Some((f.ed.cur.sec, f.ed.cur.idx));
    let note = f.ed.note();
    let hint = base.fg(t.dim).add_modifier(Modifier::ITALIC);
    let text_w = text_width(w, lay.time_w);
    for (i, row) in lay.rows.iter().enumerate().skip(*f.scroll).take(height) {
        let y = body.y + (i - *f.scroll) as u16;
        let is_active = row.field.is_some() && row.field == active;
        if is_active && geo.pad >= 2 {
            put(buf, x0 - 2, y, "▎", 1, base.fg(t.accent));
        }
        match row.kind {
            Kind::Blank => {}
            Kind::Header(sec) => {
                let lit = f.ed.cur.sec == sec;
                let style = base.fg(if lit { t.accent } else { t.muted }).add_modifier(Modifier::BOLD);
                let (label, meta) = match sec {
                    Sec::Next => (
                        "NEXT",
                        match note.open_count() {
                            0 => String::new(),
                            n => format!("{n} open"),
                        },
                    ),
                    Sec::Log => (
                        "LOG",
                        match note.done_count() {
                            0 => String::new(),
                            n => format!("{n} done"),
                        },
                    ),
                };
                put(buf, x0, y, &spaced(label), w, style);
                let mw = meta.width() as u16;
                if mw > 0 && mw + 10 < w {
                    put(buf, x0 + w - mw, y, &meta, mw, muted);
                }
            }
            Kind::LogEmpty => {
                put(buf, x0 + TEXT_X, y, "Done notes land here", text_w, hint);
            }
            Kind::More(_, n) => {
                let more = if n == 1 { "… 1 more line".to_string() } else { format!("… {n} more lines") };
                put(buf, x0 + row.x, y, &more, text_w, hint);
            }
            Kind::Item(sec) => {
                let (_, idx) = row.field.unwrap();
                let item = &note_list(note, sec)[idx];
                if row.first {
                    let (glyph, style) = match sec {
                        Sec::Next if row.placeholder => ("○", base.fg(t.dim)),
                        Sec::Next => ("○", base.fg(if is_active { t.accent } else { t.muted })),
                        Sec::Log => ("✓", base.fg(t.accent_soft)),
                    };
                    put(buf, x0 + GLYPH_X, y, glyph, 1, style);
                    if lay.time_w > 0 {
                        let shown = match item.shown_time() {
                            Some(s) => show_time(s, wide, today)
                                .map(|(s, today)| (s, if today { t.accent_soft } else { t.dim })),
                            // A new, empty note: the time it will get.
                            None if is_active && item.text.is_empty() => {
                                show_time(&note::stamp_now(), wide, today).map(|(s, _)| (s, t.faint))
                            }
                            None => None,
                        };
                        if let Some((s, color)) = shown {
                            let sw = s.width() as u16;
                            put(buf, x0 + w - sw, y, &s, sw, base.fg(color));
                        }
                    }
                }
                let tx = x0 + row.x;
                if row.placeholder {
                    put(buf, tx, y, "Add a note", text_w, hint);
                } else {
                    let style = match sec {
                        Sec::Log if !is_active => base.fg(t.muted),
                        _ => base,
                    };
                    put(buf, tx, y, &item.text[row.start..row.end], text_w + 1, style);
                }
            }
        }
    }

    // A thin scroll gauge in the right margin, only when there is more.
    if lay.rows.len() > height && geo.pad >= 2 {
        let total = lay.rows.len() as f32;
        let thumb = ((height as f32 / total) * height as f32).ceil().max(1.0) as u16;
        let top = ((*f.scroll as f32 / total) * height as f32) as u16;
        for dy in 0..thumb.min(body.height) {
            let yy = body.y + (top + dy).min(body.height - 1);
            put(buf, x0 + w + 1, yy, "│", 1, base.fg(t.faint));
        }
    }

    // The status line, pinned at the bottom: the note's times, or a remark.
    let fy = area.y + area.height - 1;
    if !compact {
        put(buf, x0, fy - 1, &"─".repeat(w as usize), w, base.fg(t.faint));
    }
    let (left, left_style) = match f.status {
        Status::Error(m) => (format!("▲ {m}"), base.fg(t.err)),
        Status::Info(m) => (m.clone(), muted),
        Status::Quiet => (details(f.ed), base.fg(t.dim)),
    };
    let mut hints: Vec<(&str, &str)> = vec![("⌃O", "editor")];
    match f.ed.cur.sec {
        Sec::Next => {
            if !note.log.is_empty() {
                hints.push(("⇥", "log"));
            }
            hints.push(("⏎", "new"));
            hints.push(("⌃T", "done"));
        }
        Sec::Log => {
            hints.push(("⇥", "next"));
            hints.push(("⌃T", "reopen"));
        }
    }
    hints.push(("esc", "hide"));
    // Drop hints from the left until they fit beside the left side.
    let left_w = left.width() as u16 + 2;
    let hints_w = |h: &[(&str, &str)]| h.iter().map(|(k, l)| (k.width() + 1 + l.width() + 2) as u16).sum::<u16>();
    while !hints.is_empty() && left_w + hints_w(&hints) > w {
        hints.remove(0);
    }
    put(buf, x0, fy, &left, w, left_style);
    let mut hx = (x0 + w).saturating_sub(hints_w(&hints).saturating_sub(2));
    for (k, l) in &hints {
        hx = put(buf, hx, fy, k, 8, base.fg(t.fg));
        hx = put(buf, hx + 1, fy, l, 12, muted) + 2;
    }

    let pos = cursor.and_then(|(ri, cx)| {
        if ri < *f.scroll || ri >= *f.scroll + height {
            return None;
        }
        Some(Position { x: (x0 + cx).min(x0 + w), y: body.y + (ri - *f.scroll) as u16 })
    });
    (pos, geo, lay)
}

fn note_list(note: &note::Note, sec: Sec) -> &[note::Item] {
    match sec {
        Sec::Next => &note.next,
        Sec::Log => &note.log,
    }
}

/// "edited 3d ago", for the top line.
pub fn ago(secs: i64) -> String {
    match secs {
        s if s < 45 => "edited just now".into(),
        s if s < 3600 => format!("edited {}m ago", (s + 30) / 60),
        s if s < 86_400 => format!("edited {}h ago", s / 3600),
        s if s < 14 * 86_400 => format!("edited {}d ago", s / 86_400),
        s if s < 60 * 86_400 => format!("edited {}w ago", s / (7 * 86_400)),
        s => format!("edited {}mo ago", s / (30 * 86_400)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::parse;

    fn long_note(lines: usize) -> String {
        (1..=lines).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn line_breaks_are_rows_of_their_own() {
        assert_eq!(wrap("ab\ncd", 10), vec![(0, 2), (3, 5)]);
        assert_eq!(wrap("ab\n\ncd", 10), vec![(0, 2), (3, 3), (4, 6)]);
        assert_eq!(wrap("ab\n", 10), vec![(0, 2), (3, 3)]);
    }

    #[test]
    fn a_long_note_folds_while_the_cursor_is_elsewhere() {
        let text = format!("## Next\n- [ ] short\n- [ ] {}\n", long_note(40).replace('\n', "\n      "));
        let mut ed = Editor::new(parse(&text));
        ed.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 0 });
        let lay = layout(&ed, 60);
        let long: Vec<&Row> = lay.rows.iter().filter(|r| r.field == Some((Sec::Next, 1))).collect();
        assert_eq!(long.len(), 3, "two rows and a fold");
        assert!(matches!(long[2].kind, Kind::More(Sec::Next, 38)));
        assert!(lay.folded(Sec::Next, 1));

        // The cursor in it: all 40 lines show.
        ed.set_cursor(Cur { sec: Sec::Next, idx: 1, col: 0 });
        let lay = layout(&ed, 60);
        assert_eq!(lay.rows.iter().filter(|r| r.field == Some((Sec::Next, 1))).count(), 40);
        assert!(!lay.folded(Sec::Next, 1));
    }

    #[test]
    fn the_cursor_finds_its_line_in_a_note_of_several() {
        let mut ed = Editor::new(parse("## Next\n- [ ] ab\n      cd\n"));
        let lay = layout(&ed, 60);
        // At the end of the first line, before its line break: on row one.
        ed.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 2 });
        let (r1, x1) = lay.locate(&ed, ed.cur).unwrap();
        // At the start of the second line: the row below, at the left.
        ed.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 3 });
        let (r2, x2) = lay.locate(&ed, ed.cur).unwrap();
        assert_eq!((r2, x1, x2), (r1 + 1, TEXT_X + 2, TEXT_X));
        // Down from the first line keeps the column, on the second.
        ed.set_cursor(Cur { sec: Sec::Next, idx: 0, col: 1 });
        let down = lay.vertical(&ed, 1, TEXT_X + 1).unwrap();
        assert_eq!(down.col, 4);
    }

    #[test]
    fn wrapping_a_huge_note_is_remembered() {
        let text = long_note(20_000);
        let first = wrapped(&text, 50);
        let again = wrapped(&text, 50);
        assert!(Rc::ptr_eq(&first, &again), "worked out once");
        assert_eq!(first.len(), 20_000);
    }

    #[test]
    fn wraps_at_spaces_and_breaks_long_words() {
        assert_eq!(wrap("", 10), vec![(0, 0)]);
        assert_eq!(wrap("hello world", 20), vec![(0, 11)]);
        let s = "hello world again";
        let parts: Vec<_> = wrap(s, 11).iter().map(|&(a, b)| &s[a..b]).collect();
        assert_eq!(parts, ["hello world ", "again"]);
        let s = "abcdefghij";
        let parts: Vec<_> = wrap(s, 4).iter().map(|&(a, b)| &s[a..b]).collect();
        assert_eq!(parts, ["abcd", "efgh", "ij"]);
        let s = "ab 日本語です";
        let parts: Vec<_> = wrap(s, 4).iter().map(|&(a, b)| &s[a..b]).collect();
        assert_eq!(parts, ["ab ", "日本", "語で", "す"]);
    }

    #[test]
    fn every_byte_is_on_exactly_one_row() {
        let s = "the quick brown fox jumps over the lazy dog, again and again";
        for width in 1..30 {
            let rows = wrap(s, width);
            assert_eq!(rows[0].0, 0);
            assert_eq!(rows.last().unwrap().1, s.len());
            for pair in rows.windows(2) {
                assert_eq!(pair[0].1, pair[1].0);
            }
        }
    }

    const NOTE: &str = "## Next\n- [ ] some words that will wrap around the narrow width <!-- added 2026-12-04 10:00:00 -->\n- [ ] a step\n\n## Log\n- [x] done thing <!-- done 2026-12-04 11:00:00 -->\n";

    #[test]
    fn cursor_round_trips_through_layout() {
        let ed = Editor::new(parse(NOTE));
        let lay = layout(&ed, 30);
        for (ri, row) in lay.rows.iter().enumerate() {
            if row.field.is_none() {
                continue;
            }
            let cur = lay.hit(&ed, ri, row.x).unwrap();
            let (back, x) = lay.locate(&ed, cur).unwrap();
            assert_eq!(back, ri, "row {ri} {row:?}");
            assert_eq!(x, row.x);
        }
    }

    #[test]
    fn times_get_their_own_column() {
        let ed = Editor::new(parse(NOTE));
        assert_eq!(layout(&ed, 60).time_w, 12);
        assert_eq!(layout(&ed, 30).time_w, 5);
        assert_eq!(layout(&ed, 20).time_w, 0);
        // Text never runs into the time column.
        let lay = layout(&ed, 50);
        let text_w = 50 - TEXT_X - 12 - TIME_GAP;
        for row in lay.rows.iter().filter(|r| r.field.is_some()) {
            let (sec, idx) = row.field.unwrap();
            assert!(ed.text(sec, idx)[row.start..row.end].trim_end().width() as u16 <= text_w);
        }
    }

    #[test]
    fn a_long_session_name_keeps_its_short_id_in_the_header() {
        let ed = Editor::new(parse(""));
        let long = "a-very-long-session-name-".repeat(4);
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 24));
        let mut scroll = 0;
        draw(
            Rect::new(0, 0, 60, 24),
            &mut buf,
            Frame {
                ed: &ed,
                theme: &INK,
                name: &long,
                short: Some("5baf6a"),
                place: "",
                edited: "edited 3d ago",
                status: &Status::Quiet,
                scroll: &mut scroll,
                follow: true,
            },
        );
        let top: String = (0..60).map(|x| buf[(x, 1)].symbol().to_string()).collect();
        assert!(top.contains("… · 5baf6a"), "{top}");
        assert!(top.contains("edited 3d ago"), "{top}");
    }

    #[test]
    fn vertical_moves_skip_headings() {
        let mut ed = Editor::new(parse(NOTE));
        let lay = layout(&ed, 60);
        ed.set_cursor(Cur { sec: Sec::Next, idx: 1, col: 3 });
        let down = lay.vertical(&ed, 1, 5).unwrap();
        assert_eq!((down.sec, down.idx), (Sec::Log, 0));
        let up = lay.vertical(&ed, -1, 0).unwrap();
        assert_eq!((up.sec, up.idx), (Sec::Next, 0));
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(5), "edited just now");
        assert_eq!(ago(600), "edited 10m ago");
        assert_eq!(ago(3 * 86_400), "edited 3d ago");
    }
}
