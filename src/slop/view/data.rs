use ratatui::style::Color;

use crate::git::slop::{Merge, RowId};
use crate::slop::agent_log::{Kind, glyph_of, text_of};
use crate::slop::model::{Model, Row};

pub struct Item {
    pub t: u64,
    pub glyph: char,
    pub text: String,
    pub src: String,
}

pub fn glyph_color(g: char) -> Color {
    match g {
        '●' => Color::Yellow,
        '✎' => Color::Blue,
        '◆' => Color::Magenta,
        '»' => Color::Cyan,
        '✓' => Color::Green,
        '✕' => Color::Red,
        _ => Color::DarkGray,
    }
}

#[cfg(test)]
impl Item {
    pub fn at(t: u64, text: &str) -> Item {
        Item { t, glyph: '✎', text: text.to_string(), src: "t".to_string() }
    }
}

pub fn activity(m: &Model, r: &Row) -> Vec<Item> {
    let mut items: Vec<Item> = r
        .log
        .events
        .iter()
        .rev()
        .take(200)
        .map(|e| Item { t: e.t, glyph: glyph_of(e), text: text_of(e), src: e.by.clone() })
        .collect();
    if let Some(commits) = m.commits_of(r.id()) {
        for c in commits.iter().take(50) {
            let text = format!("{} {}", c.id, c.subject);
            items.push(Item { t: c.time.max(0) as u64, glyph: '◆', text, src: "git".into() });
        }
    }
    if r.file_change() > 0 {
        items.push(Item {
            t: r.file_change(),
            glyph: '✎',
            text: "files changed".into(),
            src: "fs".into(),
        });
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.t));
    items
}

pub fn msg_of(r: &Row, now: u64) -> String {
    let last = r.log.events.back().map(text_of);
    let text = match r.kind(now) {
        Kind::Waiting | Kind::Error | Kind::Done | Kind::Exited => r.log.last.msg.clone().or(last),
        _ => last,
    };
    let one = text.unwrap_or_default().lines().next().unwrap_or("").trim().to_string();
    if one.is_empty() && r.log.last_t == 0 {
        "no hook: state from file changes".into()
    } else {
        one
    }
}

pub fn shared(m: &Model, a: RowId, b: RowId) -> usize {
    let (lo, hi) = (a.min(b), a.max(b));
    m.overlaps.iter().find(|o| o.a == lo && o.b == hi).map_or(0, |o| o.paths.len())
}

pub fn has_overlap(m: &Model, id: RowId) -> bool {
    m.overlaps.iter().any(|o| o.a == id || o.b == id)
}

pub fn flag(m: &Model, r: &Row) -> (&'static str, Color) {
    let behind = r.summary.as_ref().map_or(0, |s| s.behind);
    match r.merge() {
        Some(Merge::Conflict(_)) => ("▲ main", Color::Red),
        _ if has_overlap(m, r.id()) => ("▲ overlap", Color::LightYellow),
        Some(Merge::Clean) if behind > 0 => ("↓ rebase", Color::Yellow),
        Some(Merge::Clean) => ("✓ clean", Color::Green),
        Some(Merge::Unknown) => ("? check", Color::DarkGray),
        _ => ("·", Color::DarkGray),
    }
}

pub fn also(m: &Model, id: RowId, path: &str) -> Vec<String> {
    let mut names = Vec::new();
    for o in
        m.overlaps.iter().filter(|o| (o.a == id || o.b == id) && o.paths.iter().any(|p| p == path))
    {
        let other = if o.a == id { o.b } else { o.a };
        if let Some(r) = m.row(other) {
            names.push(r.name());
        }
    }
    names
}

pub struct ClashLine {
    pub pair: String,
    pub file: String,
    pub base: bool,
}

pub struct ClashRef<'a> {
    a: RowId,
    b: RowId,
    base: bool,
    file: &'a str,
}

pub fn clash_refs(m: &Model) -> impl Iterator<Item = ClashRef<'_>> {
    let pairs = m
        .overlaps
        .iter()
        .flat_map(|o| o.paths.iter().map(|p| ClashRef { a: o.a, b: o.b, base: false, file: p }));
    let bases = m.sorted().flat_map(|r| {
        r.conflicts().iter().map(|p| ClashRef { a: r.id(), b: 0, base: true, file: p })
    });
    pairs.chain(bases)
}

pub fn clash_count(m: &Model) -> usize {
    let pairs: usize = m.overlaps.iter().map(|o| o.paths.len()).sum();
    pairs + m.rows.iter().map(|r| r.conflicts().len()).sum::<usize>()
}

pub fn clash_line(m: &Model, c: ClashRef<'_>) -> ClashLine {
    let tag = |id: RowId| m.row(id).map_or('?', |r| r.tag);
    let pair = if c.base {
        format!("{}→{}", tag(c.a), m.base.name)
    } else {
        format!("{}×{}", tag(c.a), tag(c.b))
    };
    ClashLine { pair, file: c.file.to_string(), base: c.base }
}

#[cfg(test)]
pub fn clash_lines(m: &Model) -> Vec<ClashLine> {
    clash_refs(m).map(|c| clash_line(m, c)).collect()
}

pub fn agents_count(m: &Model) -> usize {
    m.rows.iter().filter(|r| r.shows_agent()).count()
}

pub fn need_count(m: &Model) -> usize {
    m.rows.iter().filter(|r| r.kind(m.now).needs_you()).count()
}

pub fn knows(r: &Row) -> &'static str {
    match (r.log.state(), r.log.by.as_deref()) {
        (Some(_), Some("hook")) => "state, prompt, tools, approvals",
        (Some(_), Some("report")) => "the state and the last message",
        (Some(_), Some("run")) => "start and exit, with the exit code",
        _ => "running or not, files it writes",
    }
}

pub fn commit_noun(n: u32) -> String {
    if n == 1 { "1 commit".to_string() } else { format!("{n} commits") }
}

pub fn file_noun(n: usize) -> String {
    if n == 1 { "1 file".to_string() } else { format!("{n} files") }
}

pub const GONE: &str = "folder missing: run git worktree prune";

pub fn note_of(m: &Model, r: &Row) -> String {
    if r.meta.prunable {
        return GONE.to_string();
    }
    let Some(s) = &r.summary else { return "loading…".to_string() };
    let mut parts = vec![format!("{}...{}", m.base.name, r.name())];
    match (s.ahead > 0, s.dirty) {
        (true, true) => parts.push(format!("{} + work tree", commit_noun(s.ahead))),
        (true, false) => parts.push(commit_noun(s.ahead)),
        (false, true) => parts.push("work tree only".to_string()),
        _ => {}
    }
    if s.behind > 0 {
        parts.push(format!("{} behind", s.behind));
    }
    if let Merge::Conflict(paths) = &s.merge {
        parts.push(format!("▲ clashes with {} in {}", m.base.name, paths.join(", ")));
    }
    parts.join(" · ")
}
