use ratatui::Frame;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::common::{Table, bold, clip, dim, fg, pad, rows_panel, text_panel};
use super::data::knows;
use crate::slop::layout::{self, Pane};
use crate::slop::model::{HookState, Model, Row};
use crate::slop::time::Marks;

pub fn render(frame: &mut Frame, m: &Model, _marks: &Marks) {
    for p in layout::panes(m) {
        let on = m.focus == p.id;
        match p.id {
            1 => rows(frame, p, m, on),
            2 => ways(frame, p, m, on),
            3 => states(frame, p, on),
            4 => format(frame, p, m, on),
            5 => hooks(frame, p, m, on),
            _ => examples(frame, p, m, on),
        }
    }
}

pub fn hints() -> Vec<(&'static str, &'static str)> {
    vec![
        ("j/k", "Move"),
        ("<tab>", "Switch list"),
        ("i", "Install hooks"),
        ("y", "Copy Claude JSON"),
        ("<esc>", "Back"),
        ("?", "Keys"),
    ]
}

fn picked(m: &Model) -> Option<&Row> {
    m.current().and_then(|id| m.row(id))
}

fn rows(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let list: Vec<&Row> = m.sorted().collect();
    let head = Line::from(dim(format!(
        "{}{}{}{}",
        pad("worktree", 22),
        pad("agent", 9),
        pad("by", 8),
        "knows"
    )));
    let t = Table {
        title: "[1]─Worktrees",
        focused: on,
        sel: m.agents_cur,
        len: list.len(),
        rowh: 1,
        head: Some(head),
    };
    rows_panel(frame, p.rect, &t, &|i, _| {
        let r = list[i];
        let agent = if r.shows_agent() { r.agent_name() } else { "-".to_string() };
        vec![Line::from(vec![
            Span::raw(pad(&r.name(), 22)),
            fg(pad(&agent, 9), Color::Cyan),
            Span::raw(pad(r.source(), 8)),
            dim(knows(r)),
        ])]
    });
}

fn way(n: &str, what: &str, cmd: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(vec![bold(n.to_string(), Color::Cyan), Span::raw(format!(" {what}"))]),
        Line::from(dim(format!("   {cmd}"))),
    ]
}

fn ways(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let mut lines = way("hook", "full state from the agent itself", "lazier hook install claude");
    lines.extend(way(
        "report",
        "a script or agent says its state",
        "lazier report waiting \"msg\"",
    ));
    lines.extend(way("run", "start and exit of any command", "lazier run -- claude"));
    lines.push(Line::from(dim("no setup: lazier still sees file changes")));
    text_panel(frame, p.rect, "[2]─Three ways to tell lazier", on, &lines, m.scroll[2]);
}

fn state(c: &str, w: &str, color: Color, what: &str) -> Line<'static> {
    Line::from(vec![bold(format!("{c} {w:<6}"), color), dim(what.to_string())])
}

fn states(frame: &mut Frame, p: Pane, on: bool) {
    let lines = vec![
        state("●", "WAIT", Color::Yellow, "needs you: approval or a question"),
        state("✕", "FAIL", Color::Red, "stopped on an error"),
        state("✓", "DONE", Color::Green, "finished its turn"),
        state("◐", "RUN", Color::Cyan, "works now"),
        state("○", "EXIT", Color::DarkGray, "the agent has ended"),
        state("·", "SEEN", Color::DarkGray, "no events: guessed from files"),
    ];
    text_panel(frame, p.rect, "[3]─States", on, &lines, 0);
}

pub fn event_lines(r: Option<&Row>) -> Vec<Line<'static>> {
    let Some(r) = r else { return vec![Line::from(dim("no worktree"))] };
    let events: Vec<String> =
        r.log.events.iter().rev().take(4).map(|e| e.to_line().trim_end().to_string()).collect();
    if events.is_empty() {
        return vec![Line::from(dim("no event yet: nothing wrote to agent.jsonl"))];
    }
    events.into_iter().rev().map(|l| Line::from(Span::raw(l))).collect()
}

fn format(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let r = picked(m);
    let name = r.map_or(String::new(), Row::name);
    let w = usize::from(p.rect.width.saturating_sub(2));
    let lines: Vec<Line<'static>> =
        event_lines(r).into_iter().map(|l| Line::from(clip(l.spans, w))).collect();
    text_panel(frame, p.rect, &format!("[4]─Format─agent.jsonl─{name}"), on, &lines, m.scroll[4]);
}

fn state_cell(s: &HookState) -> (String, Color) {
    match s {
        HookState::Installed => ("✓ installed".to_string(), Color::Green),
        HookState::Missing(n) => (format!("✕ {n} hooks missing"), Color::Yellow),
        HookState::Unknown(e) => (format!("? {}", e.lines().next().unwrap_or("")), Color::Red),
        HookState::NoPath => ("? no settings path".to_string(), Color::DarkGray),
    }
}

pub fn hook_lines(m: &Model, on: bool) -> (Vec<Line<'static>>, Vec<usize>) {
    let mut lines = Vec::new();
    let mut starts = Vec::new();
    for (i, h) in m.hooks.iter().enumerate() {
        starts.push(lines.len());
        let (text, color) = state_cell(&h.state);
        let mut head = Line::from(vec![bold(pad(h.agent, 8), Color::White), fg(text, color)]);
        if i == m.hooks_cur {
            let bg = if on { Color::Blue } else { Color::Rgb(48, 48, 56) };
            head = head.style(Style::new().bg(bg));
        }
        lines.push(head);
        let path = h.path.as_ref().map(|p| super::home_path(p)).unwrap_or_default();
        lines.push(Line::from(dim(format!("  {path}"))));
        for name in crate::agent::hook_events(h.agent) {
            let means = crate::agent::event_means(h.agent, name);
            lines.push(Line::from(vec![Span::raw(format!("  {name:<20}")), dim(means)]));
        }
        lines.push(Line::default());
    }
    (lines, starts)
}

fn hooks(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let (lines, _) = hook_lines(m, on);
    let title = "[5]─Hooks installed─event to state (i installs)";
    text_panel(frame, p.rect, title, on, &lines, m.scroll[5]);
}

fn examples(frame: &mut Frame, p: Pane, m: &Model, on: bool) {
    let lines = vec![
        Line::from(dim("tell lazier from a script:")),
        Line::from("  lazier report working \"running the tests\""),
        Line::from("  lazier report waiting \"need a decision\""),
        Line::from("  lazier report done"),
        Line::from(dim("watch any command:")),
        Line::from("  lazier run -- aider"),
        Line::from(dim("y copies the Claude hooks JSON for the settings file")),
    ];
    text_panel(frame, p.rect, "[6]─Report and run", on, &lines, m.scroll[6]);
}

pub fn hook_starts(m: &Model) -> Vec<usize> {
    hook_lines(m, false).1
}

#[cfg(test)]
pub fn hook_lines_for_test(m: &Model) -> (Vec<Line<'static>>, Vec<usize>) {
    hook_lines(m, false)
}
