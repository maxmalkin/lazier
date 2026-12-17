mod agents;
mod board;
mod common;
mod data;
mod focus;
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
    frame.render_widget(Paragraph::new(header(m)), c.header);
    match m.screen {
        Screen::Board => board::render(frame, m, marks),
        Screen::Focus(_) => focus::render(frame, m, marks, c.banner),
        Screen::Land => land::render(frame, m, marks),
        Screen::Agents => agents::render(frame, m, marks),
    }
    frame.render_widget(Paragraph::new(bar(m, c.bar.width as usize)), c.bar);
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

fn header(m: &Model) -> Line<'static> {
    let sep = || Span::raw("  ");
    let mut spans = vec![title_span(), Span::raw(" ")];
    match m.screen {
        Screen::Board => spans.extend(board_header(m)),
        Screen::Focus(id) => spans.extend(focus::header(m, id)),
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
    Line::from(spans)
}

pub fn base_text(m: &Model) -> String {
    format!("{}@{}", m.base.name, m.base.short)
}

fn board_header(m: &Model) -> Vec<Span<'static>> {
    let sep = || Span::raw("  ");
    let need = data::need_count(m);
    let clashes = data::clash_lines(m).len();
    let clash_color = if clashes > 0 { Color::Red } else { Color::DarkGray };
    let mut v = vec![Span::raw(home_path(&m.root)), sep()];
    v.extend([dim("base "), fg(base_text(m), Color::Magenta), sep()]);
    v.push(Span::raw(format!("{} agents", data::agents_count(m))));
    v.push(sep());
    v.push(bold(
        format!("{need} need you"),
        if need > 0 { Color::Yellow } else { Color::DarkGray },
    ));
    v.push(sep());
    v.push(fg(format!("{clashes} clashes"), clash_color));
    if m.no_git_watch {
        v.push(sep());
        v.push(fg("no watch", Color::Red));
    }
    v
}

fn hints(m: &Model) -> Vec<(&'static str, &'static str)> {
    let tmux = m.current().is_some_and(|id| m.can_tmux(id));
    match m.screen {
        Screen::Board => board_hints(tmux),
        Screen::Focus(_) => focus::hints(tmux),
        Screen::Land => land::hints(tmux),
        Screen::Agents => agents::hints(),
    }
}

fn board_hints(tmux: bool) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![("<enter>", "Focus"), ("L", "Land screen"), ("a", "Agents")];
    if tmux {
        v.push(("t", "Terminal"));
    }
    v.extend([("l", "Land"), ("r", "Rebase"), ("n", "New"), ("d", "Remove")]);
    v.extend([("J/K", "File"), ("?", "Keys"), ("q", "Quit")]);
    v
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
            None => ui::hint_items(&hints(m), width),
        },
    }
}

#[cfg(test)]
pub use agents::hook_lines_for_test;
pub use agents::hook_starts;
pub use common::max_scroll;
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
        (Screen::Board, 0) => board::diff_lines(m, m.selected, false).len(),
        (Screen::Board, 2) => m.row(m.selected).map_or(0, |r| data::activity(m, r).len()),
        (Screen::Focus(id), 0) => focus::diff_lines(m, id).len(),
        (Screen::Focus(id), 2) => m.row(id).map_or(0, |r| data::activity(m, r).len()),
        (Screen::Land, 2) => land::touch_lines(m, &land::land_rows(m)).len(),
        (Screen::Land, 3) => land::conflict_len(m),
        (Screen::Land, 4) => land::brief_len(m),
        (Screen::Agents, 5) => agents::hook_lines(m, false).0.len(),
        (Screen::Board, 4) => board::grid_lines(m).len() + 1 + data::clash_lines(m).len(),
        _ => 0,
    }
}
