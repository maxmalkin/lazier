mod agents;
mod board;
mod common;
mod data;
mod focus;
mod grid;
mod land;
mod overlay;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::layout;
use super::model::{Model, Overlay, Screen};
use super::time::Marks;
use crate::ui;
use common::{bold, dim, fg};

pub fn render(frame: &mut Frame, m: &Model, marks: &Marks) {
    let c = layout::chrome(m);
    frame.render_widget(Paragraph::new(header(m, c.header.width as usize)), c.header);
    match m.screen {
        Screen::Board => board::render(frame, m, marks),
        Screen::Focus(_) => focus::render(frame, m, marks, c.banner),
        Screen::Grid => grid::render(frame, m, marks),
        Screen::Land => land::render(frame, m, marks),
        Screen::Agents => agents::render(frame, m, marks),
    }
    frame.render_widget(Paragraph::new(bar(m, c.bar.width as usize)), c.bar);
    m.rows.iter().filter_map(|r| r.next_edge(m.now)).for_each(|at| marks.edge(at));
    overlay::render(frame, c.body, m);
    ui::fix_emoji(frame);
}

fn title_span() -> Span<'static> {
    Span::styled(
        " lazier · slop ",
        Style::new().fg(Color::Black).bg(Color::Green).add_modifier(Modifier::BOLD),
    )
}

pub fn home_path(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    let home = std::env::var("HOME").unwrap_or_default();
    match text.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => text,
    }
}

fn header(m: &Model, width: usize) -> Line<'static> {
    let sep = || Span::raw("  ");
    let mut spans = vec![title_span(), Span::raw(" ")];
    match m.screen {
        Screen::Board => {
            spans.extend(board_header(m, width.saturating_sub(common::width_of(&spans))))
        }
        Screen::Focus(id) => spans.extend(focus::header(m, id)),
        Screen::Grid => spans.extend(grid::header(m)),
        Screen::Land => {
            spans.push(Span::raw("› land"));
            spans.push(sep());
            spans.push(dim("onto "));
            spans.push(fg(base_text(m), Color::Magenta));
            spans.push(sep());
            spans.push(dim("how: rebase, then fast-forward"));
        }
        Screen::Agents => {
            spans.push(Span::raw("› agents"));
            spans.push(sep());
            spans.push(dim("how each worktree's agent tells lazier what it does"));
        }
    }
    Line::from(common::clip(spans, width))
}

pub fn base_text(m: &Model) -> String {
    format!("{}@{}", m.base.name, m.base.short)
}

fn board_header(m: &Model, room: usize) -> Vec<Span<'static>> {
    let sep = || Span::raw("  ");
    let need = data::need_count(m);
    let clashes = data::clash_count(m);
    let clash_color = if clashes > 0 { Color::Red } else { Color::DarkGray };
    let mut v = vec![dim("base "), fg(base_text(m), Color::Magenta), sep()];
    let agents = data::agents_count(m);
    v.push(Span::raw(format!("{agents} agent{}", if agents == 1 { "" } else { "s" })));
    v.push(sep());
    v.push(bold(
        format!("{need} need you"),
        if need > 0 { Color::Yellow } else { Color::DarkGray },
    ));
    v.push(sep());
    v.push(fg(format!("{clashes} clashes"), clash_color));
    if !m.grid.marked.is_empty() {
        v.push(sep());
        v.push(fg(format!("{} marked", m.grid.marked.len()), Color::Cyan));
    }
    if m.no_git_watch {
        v.push(sep());
        v.push(fg("no watch", Color::Red));
    }
    let path = home_path(&m.root);
    let sort = vec![sep(), dim("sort: needs you first")];
    let with_sort = room.saturating_sub(common::width_of(&v) + common::width_of(&sort) + 2);
    if with_sort >= path.chars().count() {
        v.extend(sort);
    }
    let left = room.saturating_sub(common::width_of(&v) + 2);
    if left < 4 {
        return v;
    }
    let mut out = vec![Span::raw(cut_middle(&path, left)), sep()];
    out.extend(v);
    out
}

pub fn cut_middle(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(1);
    let head = keep / 3;
    let tail = keep - head;
    let first: String = chars[..head].iter().collect();
    let last: String = chars[chars.len() - tail..].iter().collect();
    format!("{first}…{last}")
}

fn hints(m: &Model) -> Vec<(&'static str, &'static str)> {
    let tmux = m.current().is_some_and(|id| m.can_tmux(id));
    match m.screen {
        Screen::Board => board_hints(tmux),
        Screen::Focus(_) => focus::hints(tmux),
        Screen::Grid => grid::hints(tmux),
        Screen::Land => land::hints(tmux),
        Screen::Agents => agents::hints(),
    }
}

fn board_hints(tmux: bool) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("<enter>", "Focus"), ("g", "Grid"), ("L", "Land screen"), ("a", "Agents")];
    if tmux {
        v.push(("t", "Terminal"));
    }
    v.extend([("l", "Land"), ("r", "Rebase"), ("n", "New"), ("d", "Remove")]);
    v.extend([("J/K", "File"), ("space", "Mark"), ("?", "Keys"), ("q", "Quit")]);
    v
}

pub fn help_first(
    mut items: Vec<(&'static str, &'static str)>,
    width: usize,
) -> Vec<(&'static str, &'static str)> {
    let need: usize = items.iter().map(|(k, d)| d.len() + k.len() + 2).sum::<usize>()
        + 3 * items.len().saturating_sub(1);
    if need + 2 <= width {
        return items;
    }
    if let Some(at) = items.iter().position(|(k, _)| *k == "?") {
        let help = items.remove(at);
        items.insert(0, help);
    }
    items
}

fn bar(m: &Model, width: usize) -> Line<'static> {
    match &m.overlay {
        Overlay::Input { prompt, buf } => Line::from(vec![
            Span::styled(format!("{prompt}: "), Style::new().fg(Color::Cyan)),
            Span::styled(buf.clone(), Style::new().fg(Color::White)),
            Span::styled("▏", Style::new().fg(Color::White)),
        ]),
        Overlay::Confirm { .. } => Line::default(),
        Overlay::Error { .. } => Line::default(),
        Overlay::Help(_) => Line::styled(
            "scroll: j / k, arrows, wheel    close: any other key",
            Style::new().fg(Color::Cyan),
        ),
        Overlay::None => match &m.message {
            Some((ok, text)) => Line::styled(
                text.clone(),
                Style::new().fg(if *ok { Color::Green } else { Color::Red }),
            ),
            None => ui::hint_items(&help_first(hints(m), width), width),
        },
    }
}

#[cfg(test)]
pub use data::Item;
#[cfg(test)]
pub fn item_deadline(m: &Model, items: &[Item], rows: u16) -> Option<u64> {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let marks = Marks::default();
    let mut t = Terminal::new(TestBackend::new(80, rows.min(40))).unwrap();
    let area = Rect::new(0, 0, 80, 8);
    t.draw(|f| board::item_panel(f, area, "t", false, items, m, &marks)).unwrap();
    marks.next(m.now)
}
#[cfg(test)]
pub fn clash_count_pair(m: &Model) -> (usize, usize) {
    (data::clash_count(m), data::clash_lines(m).len())
}
#[cfg(test)]
pub use agents::hook_lines_for_test;
#[cfg(test)]
pub use land::not_queued_text;
#[cfg(test)]
pub fn grid_lines_for_test(m: &Model, width: usize) -> Vec<String> {
    let lines = board::grid_lines(m, width);
    lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
}
pub use agents::hook_starts;
pub use common::max_scroll;
pub use grid::tile_room;
#[cfg(test)]
pub use land::land_rows;

pub struct ListShape {
    pub head: bool,
    pub sel: usize,
    pub len: usize,
    pub rowh: u16,
}

pub fn list_shape(m: &Model, panel: u8) -> Option<ListShape> {
    let files = |id| m.row(id).and_then(|r| r.summary.as_ref()).map_or(0, |s| s.files.len());
    let shape = |head, sel, len, rowh| Some(ListShape { head, sel, len, rowh });
    let id = m.current()?;
    match (m.screen, panel) {
        (Screen::Board, 1) => shape(false, m.cursor(), m.rows.len(), board::row_height(m.area)),
        (Screen::Board, 3) => shape(false, m.file_index(id), files(id), 1),
        (Screen::Focus(id), 4) => shape(true, m.file_index(id), files(id), 1),
        (Screen::Land, 1) => shape(true, m.land_cur, m.queue().len(), 2),
        (Screen::Agents, 1) => shape(true, m.agents_cur, m.rows.len(), 1),
        _ => None,
    }
}

pub fn list_hit(m: &Model, panel: u8, area: Rect, y: u16) -> Option<usize> {
    let s = list_shape(m, panel)?;
    common::hit(area, s.head, s.sel, s.len, s.rowh, y)
}

pub fn panel_len(m: &Model, panel: u8) -> usize {
    match (m.screen, panel) {
        (Screen::Board, 0) => board::diff_text(m, m.selected, false).len(),
        (Screen::Board, 2) => m.row(m.selected).map_or(0, |r| data::activity(m, r).len()),
        (Screen::Focus(id), 0) => board::diff_text(m, id, true).len(),
        (Screen::Focus(id), 2) => m.row(id).map_or(0, |r| data::activity(m, r).len()),
        (Screen::Land, 2) => land::touch_lines(m, &land::land_rows(m)).len(),
        (Screen::Land, 3) => land::conflict_len(m),
        (Screen::Land, 4) => land::brief_len(m),
        (Screen::Agents, 5) => agents::hook_lines(m, false).0.len(),
        (Screen::Board, 4) => m.rows.len() + 2 + data::clash_count(m),
        _ => 0,
    }
}
