use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::board::{file_line, spark_line, stats};
use super::common::{age, badge, badge_span, bold, border, dim, fg, lr};
use super::data;
use crate::git::slop::{FileChange, RowId};
use crate::slop::agent_log::Kind;
use crate::slop::layout;
use crate::slop::model::{Model, Row};
use crate::slop::time::Marks;
use crate::ui;

const STATE_LINES: usize = 3;
const MOST_FILES: usize = 5;

pub fn header(m: &Model) -> Vec<Span<'static>> {
    let sep = || Span::raw("  ");
    let page = m.grid_page();
    let n = m.grid.ids.len();
    let what = if m.grid.marked.is_empty() { "worktree" } else { "marked worktree" };
    let need = data::need_count(m);
    let mut v = vec![Span::raw("› grid"), sep()];
    v.push(Span::raw(format!("{n} {what}{}", if n == 1 { "" } else { "s" })));
    v.push(sep());
    let color = if need > 0 { Color::Yellow } else { Color::DarkGray };
    v.push(bold(format!("{need} need you"), color));
    if page.count > 1 {
        v.push(sep());
        v.push(dim(format!("page {} of {}", page.at + 1, page.count)));
    }
    v
}

pub fn hints(tmux: bool) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("<enter>", "Focus"), ("tab", "Next"), ("J/K", "File")];
    if tmux {
        v.push(("t", "Terminal"));
    }
    v.extend([("l", "Land"), ("r", "Rebase"), ("?", "Keys"), ("esc", "Board")]);
    v
}

pub fn render(frame: &mut Frame, m: &Model, marks: &Marks) {
    let ids = m.grid_page().ids;
    for (p, id) in layout::panes(m).into_iter().zip(ids) {
        if let Some(r) = m.row(id) {
            tile(frame, p.rect, p.id, m, r, marks);
        }
    }
}

fn files_of(r: &Row) -> &[FileChange] {
    r.summary.as_ref().map_or(&[], |s| s.files.as_slice())
}

fn shares(height: usize, files: usize) -> (usize, usize) {
    let left = height.saturating_sub(STATE_LINES);
    let list = if left < 8 { 0 } else { files.min(left / 4).min(MOST_FILES) };
    (list, left.saturating_sub(list + 1))
}

pub fn tile_room(m: &Model, id: RowId, area: Rect) -> usize {
    let height = Block::bordered().inner(area).height as usize;
    m.row(id).map_or(0, |r| shares(height, files_of(r).len()).1)
}

fn tile(frame: &mut Frame, area: Rect, number: u8, m: &Model, r: &Row, marks: &Marks) {
    let kind = r.kind(m.now);
    let on = m.grid_current() == Some(r.id());
    let color = match kind {
        _ if on => border(true),
        Kind::Waiting | Kind::Error => badge(kind).1,
        _ => border(false),
    };
    let title = format!("[{number}]─{} {}", r.tag, r.name());
    let title = ui::shorten(&title, area.width.saturating_sub(2) as usize);
    let block = Block::bordered()
        .title(Span::styled(title, Style::new().fg(color).add_modifier(Modifier::BOLD)))
        .border_style(Style::new().fg(color));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (width, height) = (inner.width as usize, inner.height as usize);
    let mut lines = state_lines(m, r, width, marks);
    let files = files_of(r);
    let path = m.tile_file(r.id());
    let sel = files.iter().position(|f| Some(&f.path) == path.as_ref()).unwrap_or(0);
    let (list, room) = shares(height, files.len());
    let first = ui::list_offset(sel, files.len(), list);
    for (i, f) in files.iter().enumerate().skip(first).take(list) {
        let line = file_line(f, &data::also(m, r.id(), &f.path), width);
        let bg = Style::new().bg(if on { Color::Blue } else { Color::Rgb(48, 48, 56) });
        lines.push(if i == sel { line.patch_style(bg) } else { line });
    }
    lines.extend(diff_lines(m, r, path.as_deref(), (sel, files.len()), width, room));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn state_lines(m: &Model, r: &Row, width: usize, marks: &Marks) -> Vec<Line<'static>> {
    let kind = r.kind(m.now);
    let who = format!(" {} · {}", r.agent_name(), r.source());
    let (flag, flag_color) = data::flag(m, r);
    let mut work = stats(r, 3);
    work.push(Span::raw("  "));
    work.extend(spark_line(r, badge(kind).1, m.now, marks));
    vec![
        lr(vec![badge_span(kind), dim(who)], vec![dim(age(marks, r.last_t(), m.now))], width),
        Line::from(fg(ui::shorten(&data::msg_of(r, m.now), width), Color::Gray)),
        lr(work, vec![fg(flag.to_string(), flag_color)], width),
    ]
}

fn diff_lines(
    m: &Model,
    r: &Row,
    path: Option<&str>,
    (sel, len): (usize, usize),
    width: usize,
    room: usize,
) -> Vec<Line<'static>> {
    if r.meta.prunable {
        return vec![Line::from(fg(data::GONE, Color::Red))];
    }
    if r.summary.is_none() {
        return vec![Line::from(dim("loading…"))];
    }
    let Some(path) = path else {
        return vec![Line::from(dim("no changes against the base"))];
    };
    let left = vec![dim("── "), bold(path.to_string(), Color::White)];
    let mut out = vec![lr(left, vec![dim(format!("{} of {len}", sel + 1))], width)];
    match m.tile_diff(r.id(), path) {
        Some(d) => {
            let at = m.tile_scroll(r.id(), path).min(d.len().saturating_sub(room));
            out.extend(d.iter().skip(at).take(room).cloned());
        }
        None => out.push(Line::from(dim("loading…"))),
    }
    out
}
