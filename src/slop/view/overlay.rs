use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use super::common::dim;
use crate::slop::model::{Model, Overlay, Screen, Then};
use crate::ui;

pub fn render(frame: &mut Frame, body: Rect, m: &Model) {
    match &m.overlay {
        Overlay::None | Overlay::Input { .. } => {}
        Overlay::Help(scroll) => help(frame, body, m.screen, *scroll),
        Overlay::Confirm { text, then, .. } => {
            confirm(frame, body, text, matches!(then, Then::Remove(_, true)))
        }
        Overlay::Error { cmd, lines } => error(frame, body, cmd, lines),
    }
}

fn window(frame: &mut Frame, body: Rect, w: u16, h: u16, title: &str, color: Color) -> Rect {
    let area = ui::centered(body, w, h);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(Span::styled(title.to_string(), Style::new().fg(color).add_modifier(Modifier::BOLD)))
        .border_style(Style::new().fg(color));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    Rect { x: inner.x + 1.min(inner.width), width: inner.width.saturating_sub(2), ..inner }
}

fn confirm(frame: &mut Frame, body: Rect, text: &str, force: bool) {
    let rows = text.lines().count() as u16;
    let inner = window(frame, body, 64, rows + 4, " Confirm ", Color::Yellow);
    let mut lines: Vec<Line<'static>> =
        text.lines().map(|l| Line::styled(l.to_string(), Style::new().fg(Color::White))).collect();
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled(if force { "Remove anyway: " } else { "Yes: " }, ui::DESC),
        Span::styled(if force { "f" } else { "y" }, ui::KEY),
        dim(" | "),
        Span::styled("No: ", ui::DESC),
        Span::styled("n / esc", ui::KEY),
    ]));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn error(frame: &mut Frame, body: Rect, cmd: &str, output: &[String]) {
    let rows = output.len().min(14) as u16;
    let inner = window(frame, body, 72, rows + 5, " Failed ", Color::Red);
    let mut lines =
        vec![Line::styled(cmd.to_string(), Style::new().fg(Color::White)), Line::default()];
    for l in output.iter().take(14) {
        lines.push(Line::styled(l.clone(), Style::new().fg(Color::Red)));
    }
    lines.push(Line::default());
    lines.push(Line::styled("press any key to close", ui::DIM));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub fn help_lines(screen: Screen) -> Vec<(&'static str, &'static str)> {
    let mut v = match screen {
        Screen::Board => vec![
            ("j/k, arrows", "move between worktrees"),
            ("<enter>", "open one worktree"),
            ("space", "mark a worktree for the grid"),
            ("g", "grid: the marked worktrees side by side, or all"),
            ("esc", "clear the marks"),
            ("L", "open the land queue"),
            ("a", "open the agents page"),
            ("J/K", "pick a changed file"),
            ("1 2 3 4 0", "focus a panel"),
            ("pgup/pgdn", "scroll the diff"),
            ("t", "go to the terminal of the agent"),
            ("l", "land the branch on the base"),
            ("r", "rebase the branch onto the base"),
            ("R", "rebase every branch that is behind"),
            ("n", "new worktree"),
            ("d", "remove the worktree"),
        ],
        Screen::Focus(_) => vec![
            ("esc, q", "back to the board"),
            ("j/k", "pick a file"),
            ("<enter>", "full lazier on this worktree"),
            ("1 2 3 0", "show a panel in the small layout"),
            ("pgup/pgdn", "scroll the diff"),
            ("t", "go to the terminal of the agent"),
            ("l", "land the branch"),
            ("r", "rebase the branch"),
            ("b", "copy the brief for the agent"),
        ],
        Screen::Grid => vec![
            ("esc, q, g", "back to the board"),
            ("tab, j/k", "next or previous worktree, and page"),
            ("arrows, 1-6", "pick a tile"),
            ("<enter>", "open the worktree in focus"),
            ("J/K", "pick a changed file"),
            ("pgup/pgdn", "scroll the diff"),
            ("t", "go to the terminal of the agent"),
            ("l", "land the branch"),
            ("r", "rebase the branch"),
        ],
        Screen::Land => vec![
            ("esc, q", "back to the board"),
            ("J/K", "move a branch in the queue"),
            ("j/k", "pick a branch"),
            ("l", "land the picked branch"),
            ("r", "rebase the picked branch"),
            ("R", "rebase every branch that is behind"),
            ("y", "copy the brief"),
            ("s", "send the brief to the agent"),
            ("2 3 4", "show a panel in the small layout"),
        ],
        Screen::Agents => vec![
            ("esc, q", "back to the board"),
            ("j/k", "move"),
            ("tab", "switch between the rows and the agents"),
            ("i", "install the hook for the agent"),
            ("y", "copy the Claude hooks JSON"),
            ("2 3 4 5 6", "show a panel in the small layout"),
        ],
    };
    v.push(("?", "this list"));
    v
}

fn help(frame: &mut Frame, body: Rect, screen: Screen, scroll: usize) {
    let items = help_lines(screen);
    let h = (items.len() as u16 + 2).min(body.height);
    let area = ui::centered(body, 64, h);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(Span::styled(" Keys ", Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD)))
        .border_style(Style::new().fg(Color::Cyan));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<Line<'static>> = items
        .iter()
        .skip(scroll)
        .take(inner.height as usize)
        .map(|(k, d)| {
            Line::from(vec![Span::styled(format!(" {k:<14}"), ui::KEY), Span::styled(*d, ui::DESC)])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}
