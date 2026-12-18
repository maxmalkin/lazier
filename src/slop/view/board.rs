use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};

use super::common::{
    AGENT, Table, age, ahead_behind, badge, badge_span, bold, count, dim, fg, lr, msg_color, pad,
    rows_panel, soft, text_panel, text_slices, window,
};
use super::data::{self, Item, clash_line, clash_refs, glyph_color};
use crate::git::slop::{FileChange, RowId};
use crate::slop::layout::{self, Pane};
use crate::slop::model::{Model, Row};
use crate::slop::time::{Marks, spark_levels, spark_text};
use crate::ui;

pub fn render(frame: &mut Frame, m: &Model, marks: &Marks) {
    let big = layout::wide(m.area);
    for p in layout::panes(m) {
        let on = m.focus == p.id;
        match p.id {
            1 => agents(frame, p, m, marks, on, if big { 3 } else { 1 }),
            2 => activity(frame, p, m, marks, on),
            3 => changes(frame, p, m, on),
            0 => diff(frame, p, m, on),
            _ => clashes(frame, p, m, on),
        }
    }
}

pub fn row_height(area: Rect) -> u16 {
    if layout::wide(area) { 3 } else { 1 }
}

fn agents(frame: &mut Frame, p: Pane, m: &Model, marks: &Marks, on: bool, rowh: u16) {
    let rows: Vec<&Row> = m.sorted().collect();
    let t = Table {
        title: "[1]─Agents",
        focused: on,
        sel: m.cursor(),
        len: rows.len(),
        rowh,
        head: None,
    };
    rows_panel(frame, p.rect, &t, &|i, w| row_lines(m, rows[i], w, rowh, marks));
}

pub fn stats(r: &Row, rowh: u16) -> Vec<Span<'static>> {
    if r.meta.prunable {
        return vec![fg("folder missing", Color::Red)];
    }
    let Some(s) = &r.summary else { return vec![dim("…")] };
    let mut v = Vec::new();
    if rowh > 1 {
        v.push(count(s.files.len() as u32, data::file_noun(s.files.len()), Color::White));
        v.push(Span::raw(" "));
    }
    v.push(count(s.added, format!("+{}", s.added), Color::Green));
    v.push(Span::raw(" "));
    v.push(count(s.removed, format!("−{}", s.removed), Color::Red));
    v.push(Span::raw(" "));
    v.extend(ahead_behind(s));
    v
}

fn row_lines(m: &Model, r: &Row, w: usize, rowh: u16, marks: &Marks) -> Vec<Line<'static>> {
    let kind = r.kind(m.now);
    let age_text = age(marks, r.last_t(), m.now);
    let (flag, flag_color) = data::flag(m, r);
    let mut tag = bold(format!(" {} ", r.tag), Color::White);
    if m.grid.marked.contains(&r.id()) {
        tag = tag.black().on_cyan();
    }
    let name = bold(r.name(), Color::White);
    let msg = fg(data::msg_of(r, m.now), msg_color(r, kind));
    if rowh == 1 {
        let left = vec![badge_span(kind), tag, name, Span::raw("  "), msg];
        let mut right = vec![soft(format!("{age_text:>4} "))];
        right.extend(stats(r, 1));
        right.push(Span::raw(" "));
        right.push(bold(flag, flag_color));
        return vec![lr(left, right, w)];
    }
    let mut first = vec![badge_span(kind), tag, name, Span::raw("  ")];
    first.extend(who(r));
    let first = lr(first, vec![soft(age_text)], w);
    let msg = Line::from(vec![Span::raw("  "), msg]);
    let spark = spark_line(r, badge(kind).1, m.now, marks);
    let mut left = vec![Span::raw("  ")];
    left.extend(stats(r, 3));
    left.push(Span::raw("  "));
    left.extend(spark);
    let third = lr(left, vec![bold(flag, flag_color)], w);
    vec![first, msg, third]
}

pub fn who(r: &Row) -> Vec<Span<'static>> {
    let agent = if r.shows_agent() { r.agent_name() } else { "-".into() };
    let known = r.log.agent.is_some();
    vec![if known { fg(agent, AGENT) } else { dim(agent) }, dim(format!(" · {}", r.source()))]
}

pub fn spark_line(r: &Row, color: Color, now: u64, marks: &Marks) -> Vec<Span<'static>> {
    let levels = spark_levels(r.ticks.iter().copied(), now);
    if levels.iter().any(|l| *l > 0) {
        marks.spark();
    }
    vec![fg(spark_text(&levels), color)]
}

pub fn item_line(it: &Item, w: usize, now: u64, marks: &Marks) -> Line<'static> {
    let left = vec![
        soft(format!("{:>4} ", age(marks, it.t, now))),
        fg(format!("{} ", it.glyph), glyph_color(it.glyph)),
        Span::raw(it.text.clone()),
    ];
    lr(left, vec![dim(it.src.clone())], w)
}

fn activity(frame: &mut Frame, p: Pane, m: &Model, marks: &Marks, on: bool) {
    let Some(r) = m.row(m.selected) else {
        return text_panel(frame, p.rect, "[2]─Activity", on, &[], 0);
    };
    let title = format!("[2]─Activity─{}", r.name());
    item_panel(frame, p.rect, &title, on, &data::activity(m, r), m, marks);
}

pub fn item_panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    on: bool,
    items: &[Item],
    m: &Model,
    marks: &Marks,
) {
    let w = area.width.saturating_sub(2) as usize;
    let (at, h) = window(items.len(), area, m.scroll[2]);
    let lines: Vec<Line<'static>> =
        items.iter().skip(at).take(h).map(|it| item_line(it, w, m.now, marks)).collect();
    text_panel(frame, area, title, on, &lines, 0);
}

pub fn file_line(f: &FileChange, also: &[String], w: usize) -> Line<'static> {
    let left =
        vec![bold(format!("{} ", f.status), ui::mark_color(f.status)), Span::raw(f.path.clone())];
    let mut right = vec![fg(format!("+{}", f.added), Color::Green), Span::raw(" ")];
    right.push(fg(format!("−{}", f.removed), Color::Red));
    if !also.is_empty() {
        right.push(fg(format!(" ▲ also {}", also.join(", ")), Color::LightYellow));
    }
    lr(left, right, w)
}

fn changes(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let Some(r) = m.row(m.selected) else { return };
    let files = r.summary.as_ref().map(|s| s.files.as_slice()).unwrap_or(&[]);
    let title = format!("[3]─Changes vs {}", m.base.name);
    let t = Table {
        title: &title,
        focused: on,
        sel: m.file_index(r.id()),
        len: files.len(),
        rowh: 1,
        head: None,
    };
    let id = r.id();
    rows_panel(frame, p.rect, &t, &|i, w| {
        vec![file_line(&files[i], &data::also(m, id, &files[i].path), w)]
    });
}

pub struct DiffText<'a> {
    pub head: Vec<Line<'static>>,
    pub body: &'a [Line<'static>],
}

impl DiffText<'_> {
    pub fn len(&self) -> usize {
        self.head.len() + self.body.len()
    }
}

pub fn diff_text(m: &Model, id: RowId, split: bool) -> DiffText<'_> {
    let Some(r) = m.row(id) else { return DiffText { head: Vec::new(), body: &[] } };
    let mut head = Vec::new();
    if !split {
        head.push(Line::from(dim(data::note_of(m, r))));
    }
    if r.meta.prunable {
        head.push(Line::from(fg(data::GONE, Color::Red)));
        return DiffText { head, body: &[] };
    }
    let Some(path) = m.picked_file(id) else {
        head.push(Line::from(dim("no changes against the base")));
        return DiffText { head, body: &[] };
    };
    match m.diff.get(&(id, path, split)) {
        Some(d) if split => DiffText { head, body: &d.split },
        Some(d) => DiffText { head, body: &d.vs_base },
        None => {
            head.push(Line::from(dim("loading…")));
            DiffText { head, body: &[] }
        }
    }
}

fn diff(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let path = m.picked_file(m.selected).unwrap_or_default();
    let title = format!("[0]─Diff─{path}");
    let d = diff_text(m, m.selected, false);
    text_slices(frame, p.rect, &title, on, &[&d.head, d.body], m.scroll[0]);
}

fn clashes(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let mut head = grid_lines(m, p.rect.width.saturating_sub(2) as usize);
    head.push(Line::default());
    let total = head.len() + data::clash_count(m);
    let (at, h) = window(total, p.rect, m.scroll[4]);
    let mut lines: Vec<Line<'static>> = head.iter().skip(at).take(h).cloned().collect();
    let room = h.saturating_sub(lines.len());
    for c in clash_refs(m).skip(at.saturating_sub(head.len())).take(room) {
        let c = clash_line(m, c);
        let color = if c.base { Color::Red } else { Color::LightYellow };
        lines.push(Line::from(vec![fg(pad(&c.pair, 9), color), Span::raw(c.file)]));
    }
    text_panel(frame, p.rect, "[4]─Clashes", on, &lines, 0);
}

pub fn grid_lines(m: &Model, width: usize) -> Vec<Line<'static>> {
    let rows: Vec<&Row> = m.sorted().collect();
    let fit = width.saturating_sub(14) / 3;
    let shown = if rows.len() <= fit { rows.len() } else { fit.saturating_sub(1) };
    let mut head = vec![Span::raw(" ".repeat(9)), dim(pad("main", 5))];
    head.extend(rows.iter().take(shown).map(|r| dim(pad(&r.tag.to_string(), 3))));
    if shown < rows.len() {
        head.push(fg(format!("+{}", rows.len() - shown), Color::LightYellow));
    }
    let mut out = vec![Line::from(head)];
    for r in &rows {
        let mut cells = vec![Span::raw(format!("{} ", r.tag)), Span::raw(pad(&r.name(), 7))];
        let n = r.conflicts().len();
        cells.push(if n == 0 {
            fg(pad("✓", 5), Color::Green)
        } else {
            fg(pad(&format!("▲{n}"), 5), Color::Red)
        });
        for c in rows.iter().take(shown) {
            cells.push(grid_cell(m, r.id(), c.id()));
        }
        out.push(Line::from(cells));
    }
    out
}

fn grid_cell(m: &Model, a: RowId, b: RowId) -> Span<'static> {
    if a == b {
        return dim(pad("─", 3));
    }
    match data::shared(m, a, b) {
        0 => dim(pad("·", 3)),
        n => fg(pad(&n.to_string(), 3), Color::LightYellow),
    }
}
