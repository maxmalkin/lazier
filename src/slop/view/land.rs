use ratatui::Frame;
use ratatui::style::Color;
use ratatui::text::{Line, Span};

use super::common::{
    Table, badge, bold, dim, fg, pad, rows_panel, text_panel, text_slices, wrapped_panel,
};
use crate::git::slop::{Merge, RowId};
use crate::slop::agent_log::Kind;
use crate::slop::layout::{self, Pane};
use crate::slop::model::{Model, Row};
use crate::slop::time::Marks;

pub struct LandRow {
    pub id: RowId,
    pub n: usize,
    pub name: String,
    pub kind: Kind,
    pub up: (String, Color),
    pub base: (String, Color),
    pub above: (String, Color),
    pub verdict: (String, Color),
}

pub fn hints(tmux: bool) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("l", "Land"), ("r", "Rebase"), ("R", "Rebase all"), ("J/K", "Move")];
    v.extend([("j/k", "Pick"), ("y", "Copy brief")]);
    if tmux {
        v.push(("s", "Send brief"));
    }
    v.extend([("<esc>", "Back"), ("?", "Keys")]);
    v
}

fn first_shared(m: &Model, id: RowId, above: &[RowId]) -> Option<(usize, String)> {
    above.iter().enumerate().find_map(|(i, other)| {
        let (lo, hi) = (id.min(*other), id.max(*other));
        let o = m.overlaps.iter().find(|o| o.a == lo && o.b == hi)?;
        o.paths.first().map(|p| (i + 1, p.clone()))
    })
}

fn state_word(kind: Kind) -> String {
    let (text, _) = badge(kind);
    let (glyph, word) = text.split_once(' ').unwrap_or(("", text));
    format!("{glyph} {}", word.to_lowercase())
}

fn verdict(m: &Model, r: &Row, clash: &Option<(usize, String)>) -> (String, Color) {
    let kind = r.kind(m.now);
    let base = &m.base.name;
    let dirty = r.summary.as_ref().is_some_and(|s| s.dirty);
    let behind = r.summary.as_ref().map_or(0, |s| s.behind);
    let (mut text, color) = match (kind, r.merge()) {
        (Kind::Waiting, _) => ("wait: the agent asks you something.".to_string(), Color::Yellow),
        (Kind::Working, _) => ("wait: the agent works.".to_string(), Color::Cyan),
        (Kind::Error, _) => ("wait: the agent failed, look at it first.".to_string(), Color::Red),
        (_, _) if dirty => {
            ("wait: it has changes that are not committed.".to_string(), Color::Yellow)
        }
        (_, Some(Merge::Conflict(paths))) => {
            (format!("clash with {base} in {}: copy the brief (y).", paths.join(", ")), Color::Red)
        }
        (_, Some(Merge::Clean)) if behind > 0 => {
            ("ready after a rebase: r, then l.".to_string(), Color::Green)
        }
        (_, Some(Merge::Clean)) => ("ready: l lands it.".to_string(), Color::Green),
        _ => ("wait: the merge check is not done yet.".to_string(), Color::DarkGray),
    };
    if let Some((n, path)) = clash {
        text.push_str(&format!(" After #{n} lands it can clash in {path}."));
    }
    (text, color)
}

pub fn land_rows(m: &Model) -> Vec<LandRow> {
    let queue = m.queue();
    let mut out = Vec::new();
    for (i, id) in queue.iter().enumerate() {
        let Some(r) = m.row(*id) else { continue };
        let behind = r.summary.as_ref().map_or(0, |s| s.behind);
        let up = if behind == 0 {
            ("✓".to_string(), Color::Green)
        } else {
            (format!("↓{behind} behind"), Color::Yellow)
        };
        let base = match r.merge() {
            Some(Merge::Conflict(p)) => {
                (format!("▲ {}", p.first().cloned().unwrap_or_default()), Color::Red)
            }
            Some(Merge::Clean) => ("✓ clean".to_string(), Color::Green),
            _ => ("?".to_string(), Color::DarkGray),
        };
        let clash = first_shared(m, *id, &queue[..i]);
        let above = match &clash {
            Some((_, p)) => (format!("▲ {p}"), Color::LightYellow),
            None => ("✓".to_string(), Color::Green),
        };
        let verdict = verdict(m, r, &clash);
        out.push(LandRow {
            id: *id,
            n: i + 1,
            name: r.name(),
            kind: r.kind(m.now),
            up,
            base,
            above,
            verdict,
        });
    }
    out
}

pub fn render(frame: &mut Frame, m: &Model, _marks: &Marks) {
    let rows = land_rows(m);
    for p in layout::panes(m) {
        let on = m.focus == p.id;
        match p.id {
            1 => queue(frame, p, m, &rows, on),
            2 => touches(frame, p, m, &rows, on),
            3 => conflict(frame, p, m, &rows, on),
            5 => after(frame, p),
            _ => brief(frame, p, m, &rows, on),
        }
    }
}

fn queue(frame: &mut Frame, p: Pane, m: &Model, rows: &[LandRow], on: bool) {
    let w = p.rect.width.saturating_sub(2) as usize;
    let cols = Cols::new(w);
    let head = Line::from(dim(cols.head()));
    let t = Table {
        title: "[1]─Land queue",
        focused: on,
        sel: m.land_cur,
        len: rows.len(),
        rowh: 2,
        head: Some(head),
    };
    rows_panel(frame, p.rect, &t, &|i, _| row_lines(&rows[i], &cols));
    if rows.is_empty() {
        let inner = ratatui::widgets::Block::bordered().inner(p.rect);
        let note = Line::from(dim("no branch has commits ahead of the base"));
        let rect = ratatui::layout::Rect {
            y: inner.y + 1.min(inner.height),
            height: 1.min(inner.height),
            ..inner
        };
        frame.render_widget(ratatui::widgets::Paragraph::new(note), rect);
    }
    not_in_queue(frame, p, m, rows.len());
}

const AFTER: [&str; 4] = [
    "1  The base moves and every row is checked again.",
    "2  Rows that now clash turn red: copy them a brief with y.",
    "3  Remove the landed worktree and its branch with d.",
    "4  Rebase the clean rows that are behind with R.",
];

fn after(frame: &mut Frame, p: Pane) {
    let lines: Vec<Line<'static>> = AFTER.iter().map(|l| Line::from(dim(*l))).collect();
    text_panel(frame, p.rect, "[5]─After a branch lands", false, &lines, 0);
}

pub fn not_queued_text(m: &Model, width: usize) -> Option<String> {
    let out = m.not_queued();
    if out.is_empty() {
        return None;
    }
    let one = |r: &&Row| {
        let word = badge(r.kind(m.now)).0.split_once(' ').map_or("", |(_, w)| w).to_lowercase();
        match r.summary.as_ref().map_or(0, |s| s.behind) {
            0 => format!("{} ({word})", r.name()),
            n => format!("{} ({word}, {n} behind)", r.name()),
        }
    };
    let names: Vec<String> = out.iter().map(one).collect();
    Some(crate::ui::shorten(&format!("Not in the queue: {}", names.join(", ")), width))
}

fn not_in_queue(frame: &mut Frame, p: Pane, m: &Model, queued: usize) {
    let inner = ratatui::widgets::Block::bordered().inner(p.rect);
    let used = if queued == 0 { 2 } else { 1 + 2 * queued as u16 };
    let Some(text) = not_queued_text(m, inner.width as usize).filter(|_| used < inner.height)
    else {
        return;
    };
    let rect = ratatui::layout::Rect { y: inner.y + used, height: 1, ..inner };
    frame.render_widget(ratatui::widgets::Paragraph::new(Line::from(dim(text))), rect);
}

struct Cols {
    name: usize,
}

impl Cols {
    const STATE: usize = 11;
    const UP: usize = 11;
    const BASE: usize = 16;
    const ABOVE: usize = 16;

    fn new(w: usize) -> Cols {
        let fixed = 3 + Self::STATE + Self::UP + Self::BASE + Self::ABOVE;
        Cols { name: w.saturating_sub(fixed).clamp(6, 22) }
    }

    fn head(&self) -> String {
        let n = self.name;
        format!(
            "{}{}{}{}{}{}",
            pad("#", 3),
            pad("branch", n + 1),
            pad("agent", Self::STATE),
            pad("up to date", Self::UP),
            pad("vs base", Self::BASE),
            "vs rows above"
        )
    }
}

fn row_lines(r: &LandRow, c: &Cols) -> Vec<Line<'static>> {
    let (_, kc) = badge(r.kind);
    let cells = vec![
        Span::raw(pad(&r.n.to_string(), 3)),
        bold(pad(&r.name, c.name + 1), Color::White),
        fg(pad(&state_word(r.kind), Cols::STATE), kc),
        fg(pad(&r.up.0, Cols::UP), r.up.1),
        fg(pad(&r.base.0, Cols::BASE), r.base.1),
        fg(r.above.0.clone(), r.above.1),
    ];
    let said = Line::from(vec![Span::raw("   "), fg(r.verdict.0.clone(), r.verdict.1)]);
    vec![Line::from(cells), said]
}

pub fn touch_lines(m: &Model, rows: &[LandRow]) -> Vec<Line<'static>> {
    let ids: Vec<&Row> = rows.iter().filter_map(|r| m.row(r.id)).collect();
    let mut paths: Vec<String> = Vec::new();
    for r in &ids {
        let files = r.summary.iter().flat_map(|s| s.files.iter().map(|f| f.path.clone()));
        for p in files.chain(r.conflicts().iter().cloned()) {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    let mark = |r: &Row, p: &str| -> Option<char> {
        if r.conflicts().iter().any(|c| c == p) {
            return Some('▲');
        }
        r.summary.as_ref()?.files.iter().find(|f| f.path == p).map(|f| f.status)
    };
    let mut table: Vec<(String, Vec<Option<char>>)> =
        paths.into_iter().map(|p| (p.clone(), ids.iter().map(|r| mark(r, &p)).collect())).collect();
    table.retain(|(_, marks)| marks.iter().flatten().count() > 1 || marks.contains(&Some('▲')));
    table.sort_by_key(|(p, marks)| (std::cmp::Reverse(marks.iter().flatten().count()), p.clone()));
    let mut out = vec![Line::from(dim(format!(
        "{}{}",
        pad("file", 28),
        ids.iter().map(|r| pad(&r.tag.to_string(), 3)).collect::<String>()
    )))];
    for (path, marks) in table {
        let many = marks.iter().flatten().count() > 1;
        let mut spans = vec![Span::raw(pad(&path, 28))];
        for mk in marks {
            spans.push(match mk {
                Some('▲') => bold(pad("▲", 3), Color::Red),
                Some(c) if many => fg(pad(&c.to_string(), 3), Color::LightYellow),
                Some(c) => Span::raw(pad(&c.to_string(), 3)),
                None => dim(pad("·", 3)),
            });
        }
        out.push(Line::from(spans));
    }
    out.push(Line::default());
    out.push(Line::from(dim(
        "two or more marks: two rows change the file. ▲: it clashes with the base",
    )));
    out
}

fn touches(frame: &mut Frame, p: Pane, m: &Model, rows: &[LandRow], on: bool) {
    let lines = touch_lines(m, rows);
    text_panel(frame, p.rect, "[2]─Who touches what", on, &lines, m.scroll[2]);
}

fn conflict(frame: &mut Frame, p: Pane, m: &Model, rows: &[LandRow], on: bool) {
    let Some(r) = m.land_cur_row(rows) else {
        return text_panel(frame, p.rect, "[3]─Conflict", on, &[], 0);
    };
    let path = r.conflicts().first().cloned();
    let title = match &path {
        Some(f) => format!("[3]─Conflict─{} into {}─{f}", r.name(), m.base.name),
        None => "[3]─Conflict".to_string(),
    };
    let mut note = Vec::new();
    let body: &[Line<'static>] = match path.and_then(|f| m.conflict.get(&(r.id(), f))) {
        Some(Some(lines)) => lines,
        Some(None) => {
            note.push(Line::from(dim("the merge result is not available")));
            &[]
        }
        None if r.conflicts().is_empty() => {
            note.push(Line::from(dim(format!("{} has no clash with {}", r.name(), m.base.name))));
            &[]
        }
        None => {
            note.push(Line::from(dim("loading…")));
            &[]
        }
    };
    text_slices(frame, p.rect, &title, on, &[&note, body], m.scroll[3]);
}

pub fn brief_lines(m: &Model, id: Option<RowId>) -> Vec<Line<'static>> {
    let text = id.and_then(|i| m.brief_text(i));
    let mut lines: Vec<Line<'static>> = match text {
        Some(t) => t.lines().map(|l| Line::from(Span::raw(l.to_string()))).collect(),
        None => vec![Line::from(dim("loading…"))],
    };
    lines.push(Line::default());
    let how = if m.env.in_tmux {
        "Any agent can take this: paste it, or send it with s to its tmux pane."
    } else {
        "Any agent can take this: paste it into the agent."
    };
    lines.push(Line::from(dim(how)));
    lines
}

fn brief(frame: &mut Frame, p: Pane, m: &Model, rows: &[LandRow], on: bool) {
    let id = m.land_cur_row(rows).map(Row::id);
    let lines = brief_lines(m, id);
    wrapped_panel(frame, p.rect, "[4]─Brief for the agent (y copies it)", on, lines, m.scroll[4]);
}

impl Model {
    pub fn land_cur_row<'a>(&'a self, rows: &[LandRow]) -> Option<&'a Row> {
        let at = self.land_cur.min(rows.len().saturating_sub(1));
        rows.get(at).and_then(|r| self.row(r.id))
    }
}

pub fn conflict_len(m: &Model) -> usize {
    let rows = land_rows(m);
    let Some(r) = m.land_cur_row(&rows) else { return 0 };
    let path = r.conflicts().first().cloned();
    match path.and_then(|f| m.conflict.get(&(r.id(), f))) {
        Some(Some(lines)) => lines.len(),
        _ => 1,
    }
}

pub fn brief_len(m: &Model) -> usize {
    let width = layout::find(m, 4).map_or(1, |r| r.width.saturating_sub(2).max(1) as usize);
    let rows = land_rows(m);
    let id = m.land_cur_row(&rows).map(Row::id);
    brief_lines(m, id)
        .iter()
        .map(|l| {
            l.spans.iter().map(|s| s.content.chars().count()).sum::<usize>().div_ceil(width).max(1)
        })
        .sum()
}
