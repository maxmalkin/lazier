use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::agent_log::Kind;
use super::fixture::*;
use super::model::{Model, Overlay, Screen};
use crate::event::Msg;

fn snap(name: &str, m: &mut Model, w: u16, h: u16) {
    settle(m);
    let t = draw(m, w, h);
    insta::with_settings!({snapshot_path => "../snapshots", prepend_module_to_snapshot => false}, {
        insta::assert_snapshot!(name, t.backend());
    });
}

pub fn key(m: &mut Model, c: char) {
    m.update(Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)));
}

pub fn code(m: &mut Model, c: KeyCode) {
    m.update(Msg::Key(KeyEvent::new(c, KeyModifiers::NONE)));
}

#[test]
fn board_160x45() {
    snap("lazier__slop__tests__board_160x45", &mut sample(), 160, 45);
}

#[test]
fn board_80x24() {
    snap("lazier__slop__tests__board_80x24", &mut sample(), 80, 24);
}

#[test]
fn rows_sort_by_need_then_recent_activity() {
    let m = sample();
    let kinds: Vec<(u32, Kind)> = m.sorted().map(|r| (r.id(), r.kind(NOW))).collect();
    let want = [
        (2, Kind::Waiting),
        (3, Kind::Done),
        (4, Kind::Done),
        (5, Kind::Working),
        (6, Kind::Working),
        (1, Kind::Idle),
        (7, Kind::Exited),
    ];
    assert_eq!(kinds, want);
}

#[test]
fn the_selection_follows_the_row_when_the_order_changes() {
    let mut m = sample();
    m.select_row(5);
    assert_eq!(m.cursor(), 3);
    m.take_events(5, vec![ev(0, Some(crate::agent::State::Waiting), "codex", "report", "approve")]);
    m.resort();
    assert_eq!(m.selected, 5);
    assert_eq!(m.cursor(), 0);
    m.select_row(2);
    assert_eq!(m.cursor(), 1);
}

#[test]
fn a_seen_row_is_working_for_a_minute() {
    let mut m = sample();
    assert_eq!(m.row(6).unwrap().kind(NOW), Kind::Working);
    assert_eq!(m.row(6).unwrap().seen_edge(NOW), Some(NOW - 40 + 60));
    assert_eq!(m.row(6).unwrap().kind(NOW + 20), Kind::Idle);
    assert_eq!(m.row(6).unwrap().kind(NOW + 19), Kind::Working);
    assert_eq!(m.row(6).unwrap().source(), "seen");
    assert_eq!(m.row(2).unwrap().source(), "hook");
    m.tick(NOW + 100);
    assert_eq!(m.sorted().map(|r| r.id()).collect::<Vec<_>>(), [2, 3, 4, 5, 6, 1, 7]);
}

#[test]
fn tags_use_the_first_free_letter() {
    let m = sample();
    let tags: Vec<char> = m.rows.iter().map(|r| r.tag).collect();
    assert_eq!(tags, ['M', 'S', 'E', 'D', 'W', 'I', 'B']);
    let used = std::collections::HashSet::from(['S', 'L']);
    assert_eq!(super::model::assign_tag("slop", &used), 'O');
    let all: std::collections::HashSet<char> = "SLOP".chars().collect();
    assert_eq!(super::model::assign_tag("slop", &all), 'A');
}

#[test]
fn the_busy_rule_reads_the_newest_events() {
    let mut m = sample();
    assert!(m.busy(2));
    assert!(!m.busy(3));
    assert!(m.busy(5));
    assert!(m.busy(6));
    let ids = m.busy_ids();
    assert_eq!(ids, [2, 5, 6]);
    assert!(matches!(m.overlay, Overlay::None));
    assert_eq!(m.screen, Screen::Board);
}
