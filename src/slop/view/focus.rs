use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::board::item_line;
use super::common::{Table, age, badge, bold, dim, fg, lr, rows_panel, text_panel};
use super::data::{self, also};
use crate::agent::State;
use crate::git::slop::{FileChange, RowId};
use crate::slop::agent_log::{Kind, Session};
use crate::slop::layout::{self, Pane};
use crate::slop::model::{Model, Row};
use crate::slop::time::Marks;
use crate::ui;

pub fn render(frame: &mut Frame, m: &Model, marks: &Marks, banner: Option<Rect>) {
    let Screen::Focus(id) = m.screen else { return };
    let Some(row) = m.row(id) else { return };
    if let Some(area) = banner {
        render_banner(frame, area, m, row, marks);
    }
    for p in layout::panes(m) {
        let on = m.focus == p.id;
        match p.id {
            1 => agents(frame, p, row, marks, on, m.now),
            2 => timeline(frame, p, m, row, marks, on),
            3 => commits(frame, p, m, row, marks, on),
            4 => files(frame, p, m, row, on),
            _ => diff(frame, p, m, id, on),
        }
    }
}

use crate::slop::model::Screen;

pub fn header(m: &Model, id: RowId) -> Vec<Span<'static>> {
    let Some(r) = m.row(id) else { return Vec::new() };
    let sep = || Span::raw("  ");
    let mut v = vec![
        Span::raw(format!("› {}", r.name())),
        sep(),
        Span::raw(super::home_path(&r.meta.path)),
        sep(),
        dim(branch_label(r).0),
        fg(branch_label(r).1, Color::Blue),
        dim(" · base "),
        fg(super::base_text(m), Color::Magenta),
    ];
    if r.meta.prunable {
        v.push(sep());
        v.push(fg("folder missing", Color::Red));
    } else if let Some(s) = &r.summary {
        v.push(sep());
        v.push(dim(format!("↑{} ↓{}", s.ahead, s.behind)));
    }
    v.push(sep());
    v.push(dim("esc: back to the board"));
    v
}

pub fn hints(tmux: bool) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("<esc>", "Back"), ("j/k", "File"), ("<enter>", "Full lazier here")];
    if tmux {
        v.push(("t", "Terminal"));
    }
    v.extend([("l", "Land"), ("r", "Rebase"), ("b", "Copy brief"), ("?", "Keys")]);
    v
}

fn branch_label(r: &Row) -> (&'static str, String) {
    let attached = r.summary.as_ref().map_or(r.meta.branch.is_some(), |s| s.branch.is_some());
    if attached {
        return ("branch ", r.name());
    }
    let head = r.summary.as_ref().map_or(r.meta.head.as_str(), |s| s.head.as_str());
    ("detached at ", head.chars().take(7).collect())
}

fn render_banner(frame: &mut Frame, area: Rect, m: &Model, r: &Row, marks: &Marks) {
    let kind = r.kind(m.now);
    let (word, color) = badge(kind);
    let word = word.split_once(' ').map_or(word, |(_, w)| w);
    let since = age(marks, r.log.last.t, m.now);
    let msg = r.log.last.msg.clone().unwrap_or_default();
    let session = r.log.sessions.last().filter(|s| s.named).map(|s| short_id(&s.id));
    let mut left = vec![bold(format!("{} {word} {since}", glyph_of(kind)), color), Span::raw("  ")];
    left.push(Span::raw(r.agent_name()));
    if let Some(s) = session {
        left.push(dim(format!(" session {s} ")));
    }
    left.push(bold(msg, Color::White));
    let mut right = vec![];
    if m.can_tmux(r.id()) {
        right.extend([dim("Go to its terminal: "), Span::styled("t", ui::KEY), dim(" | ")]);
    }
    right.extend([dim("Copy the brief: "), Span::styled("b", ui::KEY)]);
    if area.height >= 3 {
        let block = Block::bordered().border_style(Style::new().fg(color));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        frame.render_widget(Paragraph::new(lr(left, right, inner.width as usize)), inner);
    } else {
        frame.render_widget(Paragraph::new(lr(left, right, area.width as usize)), area);
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(4).collect()
}

fn plural(n: u32, noun: &str) -> String {
    if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") }
}

fn glyph_of(kind: Kind) -> char {
    badge(kind).0.chars().next().unwrap_or(' ')
}

fn session_state(s: Option<State>) -> (&'static str, Color) {
    match s {
        Some(State::Waiting) => ("● WAIT", Color::Yellow),
        Some(State::Done) => ("✓ DONE", Color::Green),
        Some(State::Working) => ("◐ RUN", Color::Cyan),
        Some(State::Error) => ("✕ FAIL", Color::Red),
        Some(State::Exited) => ("○ EXIT", Color::DarkGray),
        None => ("· SEEN", Color::DarkGray),
    }
}

fn session_lines(s: &Session, w: usize, now: u64, marks: &Marks) -> Vec<Line<'static>> {
    let (word, color) = session_state(s.state);
    let id = if s.named { format!(" · session {}", short_id(&s.id)) } else { String::new() };
    let first = lr(
        vec![bold(format!("{word:<7}"), color), Span::raw(format!("{}{id}", s.agent))],
        vec![dim(age(marks, s.last, now))],
        w,
    );
    let what =
        Line::from(vec![Span::raw("  "), fg(s.msg.clone().unwrap_or_default(), Color::Gray)]);
    let subs =
        if s.subs > 0 { format!(" · {}", plural(s.subs, "subagent run")) } else { String::new() };
    let started = age(marks, s.start, now);
    let tools = plural(s.tools, "tool call");
    let meta = format!("  started {started} ago · {tools}{subs}");
    vec![first, what, Line::from(dim(meta))]
}

fn agents(frame: &mut Frame, p: Pane, r: &Row, marks: &Marks, on: bool, now: u64) {
    let w = p.rect.width.saturating_sub(2) as usize;
    let mut sessions: Vec<&Session> = r.log.sessions.iter().collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.last));
    let mut lines: Vec<Line<'static>> =
        sessions.iter().flat_map(|s| session_lines(s, w, now, marks)).collect();
    if lines.is_empty() {
        lines.push(Line::from(dim("no agent events here: the state comes from file changes")));
    }
    text_panel(frame, p.rect, "[1]─Agents in this worktree", on, &lines, 0);
}

fn timeline(frame: &mut Frame, p: Pane, m: &Model, r: &Row, marks: &Marks, on: bool) {
    let w = p.rect.width.saturating_sub(2) as usize;
    let lines: Vec<Line<'static>> =
        data::activity(m, r).iter().map(|it| item_line(it, w, m.now, marks)).collect();
    text_panel(frame, p.rect, "[2]─Timeline", on, &lines, m.scroll[2]);
}

fn commits(frame: &mut Frame, p: Pane, m: &Model, r: &Row, marks: &Marks, on: bool) {
    let w = p.rect.width.saturating_sub(2) as usize;
    let list = m.commits_of(r.id()).map(Vec::as_slice).unwrap_or(&[]);
    let lines: Vec<Line<'static>> = list
        .iter()
        .map(|c| {
            let left = vec![
                fg("● ", Color::Magenta),
                dim(format!("{} ", c.id)),
                Span::raw(c.subject.clone()),
            ];
            lr(left, vec![dim(age(marks, c.time.max(0) as u64, m.now))], w)
        })
        .collect();
    let title = format!("[3]─Commits not on {}", m.base.name);
    text_panel(frame, p.rect, &title, on, &lines, 0);
}

fn mark(on: bool, ch: char, color: Color) -> Span<'static> {
    if on { bold(format!("{ch} "), color) } else { dim("· ") }
}

pub fn file_row(f: &FileChange, shared: &[String], w: usize) -> Line<'static> {
    let mut left = vec![mark(f.committed, 'C', Color::Magenta)];
    left.extend([mark(f.staged, 'S', Color::Green), mark(f.work, 'W', Color::Red)]);
    left.push(Span::raw(f.path.clone()));
    let mut right =
        vec![fg(format!("+{} ", f.added), Color::Green), fg(format!("−{}", f.removed), Color::Red)];
    if !shared.is_empty() {
        right.push(fg(format!("  ▲ {}", shared.join(", ")), Color::LightYellow));
    }
    lr(left, right, w)
}

fn files(frame: &mut Frame, p: Pane, m: &Model, r: &Row, on: bool) {
    let list = r.summary.as_ref().map(|s| s.files.as_slice()).unwrap_or(&[]);
    let title = format!("[4]─Files vs {}", m.base.name);
    let head = Line::from(dim("C S W path"));
    let t = Table {
        title: &title,
        focused: on,
        sel: m.file_index(r.id()),
        len: list.len(),
        rowh: 1,
        head: Some(head),
    };
    let id = r.id();
    rows_panel(frame, p.rect, &t, &|i, w| vec![file_row(&list[i], &also(m, id, &list[i].path), w)]);
}

pub fn diff_lines(m: &Model, id: RowId) -> Vec<Line<'static>> {
    let Some(r) = m.row(id) else { return Vec::new() };
    if r.meta.prunable {
        return vec![Line::from(fg(data::GONE, Color::Red))];
    }
    let Some(path) = m.picked_file(id) else {
        return vec![Line::from(dim("no changes against the base"))];
    };
    let Some(d) = m.diff.get(&(id, path, true)) else {
        return vec![Line::from(dim("loading…"))];
    };
    let head =
        r.summary.as_ref().map(|s| s.head.chars().take(7).collect::<String>()).unwrap_or_default();
    let mut out = Vec::new();
    if !d.committed.is_empty() {
        out.push(Line::from(bold(
            format!("── committed on {} ({head}) ──", r.name()),
            Color::DarkGray,
        )));
        out.extend(d.committed.iter().cloned());
        out.push(Line::default());
    }
    if !d.work.is_empty() {
        out.push(Line::from(bold("── work tree, not committed ──", Color::DarkGray)));
        out.extend(d.work.iter().cloned());
    }
    if out.is_empty() {
        out.push(Line::from(dim("no diff for this file")));
    }
    out
}

fn diff(frame: &mut Frame, p: Pane, m: &Model, id: RowId, on: bool) {
    let path = m.picked_file(id).unwrap_or_default();
    let lines = diff_lines(m, id);
    text_panel(frame, p.rect, &format!("[0]─Diff─{path}"), on, &lines, m.scroll[0]);
}
