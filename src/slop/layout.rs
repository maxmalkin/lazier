use ratatui::layout::{Constraint, Layout, Rect};

use super::agent_log::Kind;
use super::model::{Model, Screen};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub id: u8,
    pub rect: Rect,
}

pub struct Chrome {
    pub header: Rect,
    pub banner: Option<Rect>,
    pub body: Rect,
    pub bar: Rect,
}

pub fn wide(area: Rect) -> bool {
    area.width >= 120 && area.height >= 30
}

pub fn shows_banner(m: &Model) -> bool {
    let Screen::Focus(id) = m.screen else { return false };
    m.row(id).is_some_and(|r| matches!(r.kind(m.now), Kind::Waiting | Kind::Error))
}

pub fn chrome(m: &Model) -> Chrome {
    let banner_h = match (shows_banner(m), wide(m.area)) {
        (false, _) => 0,
        (true, true) => 3,
        (true, false) => 1,
    };
    let [header, banner, body, bar] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(banner_h),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(m.area);
    Chrome { header, banner: (banner_h > 0).then_some(banner), body, bar }
}

fn pane(id: u8, rect: Rect) -> Pane {
    Pane { id, rect }
}

fn clamp_h(want: u16, lo: u16, hi: u16) -> u16 {
    want.max(lo).min(hi.max(lo))
}

pub fn panes(m: &Model) -> Vec<Pane> {
    let body = chrome(m).body;
    let big = wide(m.area);
    match m.screen {
        Screen::Board => board(body, big),
        Screen::Focus(_) => focus(m, body, big),
        Screen::Grid => grid(m, body),
        Screen::Land => land(m, body, big),
        Screen::Agents => agents(m, body, big),
    }
}

fn board(body: Rect, big: bool) -> Vec<Pane> {
    if big {
        let left_w = clamp_h(body.width * 2 / 5, 56, 80).min(body.width);
        let [left, right] =
            Layout::horizontal([Constraint::Length(left_w), Constraint::Fill(1)]).areas(body);
        let clash_h = clamp_h(body.height / 3, 9, 16);
        let [p1, p4] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(clash_h)]).areas(left);
        let top_h = clamp_h(body.height * 2 / 5, 8, 16);
        let [top, p0] =
            Layout::vertical([Constraint::Length(top_h), Constraint::Fill(1)]).areas(right);
        let [p2, p3] = Layout::horizontal([Constraint::Percentage(50); 2]).areas(top);
        return vec![pane(1, p1), pane(2, p2), pane(3, p3), pane(0, p0), pane(4, p4)];
    }
    if body.width < 40 || body.height < 14 {
        return vec![pane(1, body)];
    }
    let list_h = clamp_h(body.height * 9 / 20, 6, 14);
    let [top, bottom] =
        Layout::vertical([Constraint::Length(list_h), Constraint::Fill(1)]).areas(body);
    let [p3, p0] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(bottom);
    vec![pane(1, top), pane(3, p3), pane(0, p0)]
}

fn grid(m: &Model, body: Rect) -> Vec<Pane> {
    let tiles = super::grid::rects(body, m.grid_page().ids.len());
    (1..).zip(tiles).map(|(id, rect)| pane(id, rect)).collect()
}

fn lower_only(body: Rect, top_h: u16, top: u8, lower: u8) -> Vec<Pane> {
    if body.height < 10 || body.width < 30 {
        return vec![pane(lower, body)];
    }
    let [a, b] = Layout::vertical([Constraint::Length(top_h), Constraint::Fill(1)]).areas(body);
    vec![pane(top, a), pane(lower, b)]
}

fn count(m: &Model, f: impl Fn(&super::model::Row) -> usize) -> usize {
    match m.screen {
        Screen::Focus(id) => m.row(id).map_or(0, f),
        _ => 0,
    }
}

fn focus(m: &Model, body: Rect, big: bool) -> Vec<Pane> {
    let files = count(m, |r| r.summary.as_ref().map_or(0, |s| s.files.len())) as u16;
    if !big {
        let top_h = clamp_h(files + 2, 4, 8);
        let lower = if m.lower <= 3 { m.lower } else { 0 };
        return lower_only(body, top_h, 4, lower);
    }
    let sessions = count(m, |r| r.log.sessions.len()).max(1) as u16;
    let commits = m.current().and_then(|id| m.commits_of(id)).map_or(1, |c| c.len().max(1)) as u16;
    let left_w = clamp_h(body.width * 2 / 5, 50, 80).min(body.width);
    let [left, right] =
        Layout::horizontal([Constraint::Length(left_w), Constraint::Fill(1)]).areas(body);
    let [p1, p2, p3] = Layout::vertical([
        Constraint::Length(clamp_h(sessions * 3 + 2, 5, 11)),
        Constraint::Fill(1),
        Constraint::Length(clamp_h(commits + 2, 5, 9)),
    ])
    .areas(left);
    let files_h = clamp_h(files + 3, 6, body.height * 2 / 5);
    let [p4, p0] =
        Layout::vertical([Constraint::Length(files_h), Constraint::Fill(1)]).areas(right);
    vec![pane(1, p1), pane(2, p2), pane(3, p3), pane(4, p4), pane(0, p0)]
}

pub const AFTER_LINES: u16 = 4;

fn land(m: &Model, body: Rect, big: bool) -> Vec<Pane> {
    let note = u16::from(!m.not_queued().is_empty());
    let rows = m.queue().len() as u16;
    if !big {
        let top_h = clamp_h(rows * 2 + 3 + note, 5, body.height * 11 / 20);
        let lower = if (2..=4).contains(&m.lower) { m.lower } else { 4 };
        return lower_only(body, top_h, 1, lower);
    }
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(body);
    let q_h = clamp_h(rows * 2 + 3 + note, 8, body.height * 11 / 20);
    let after_h = if body.height >= q_h + 12 + AFTER_LINES + 2 { AFTER_LINES + 2 } else { 0 };
    let [p1, p2, p5] = Layout::vertical([
        Constraint::Length(q_h),
        Constraint::Fill(1),
        Constraint::Length(after_h),
    ])
    .areas(left);
    let brief_h = clamp_h(body.height * 2 / 5, 7, 14);
    let [p3, p4] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(brief_h)]).areas(right);
    let mut v = vec![pane(1, p1), pane(2, p2), pane(3, p3), pane(4, p4)];
    v.extend((after_h > 0).then(|| pane(5, p5)));
    v
}

fn agents(m: &Model, body: Rect, big: bool) -> Vec<Pane> {
    if !big {
        let top_h = clamp_h(m.rows.len() as u16 + 3, 5, body.height * 2 / 5);
        let lower = if (2..=6).contains(&m.lower) { m.lower } else { 5 };
        return lower_only(body, top_h, 1, lower);
    }
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(body);
    let [p1, p2, p3] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(9), Constraint::Length(7)])
            .areas(left);
    let [p4, p5, p6] =
        Layout::vertical([Constraint::Length(8), Constraint::Fill(1), Constraint::Length(10)])
            .areas(right);
    vec![pane(1, p1), pane(2, p2), pane(3, p3), pane(4, p4), pane(5, p5), pane(6, p6)]
}

pub fn find(m: &Model, id: u8) -> Option<Rect> {
    panes(m).into_iter().find(|p| p.id == id).map(|p| p.rect)
}
