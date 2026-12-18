use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEventKind};
use ratatui::layout::Rect;

use super::fixture::*;
use super::grid::rects;
use super::model::{Model, Out, Screen};
use super::tests::{code, key, mouse, screen_text, snap};
use crate::git::slop::{DiffReply, Merge, Request, SlopMsg};

fn open(m: &mut Model, marks: &[u32], w: u16, h: u16) {
    m.area = Rect::new(0, 0, w, h);
    for id in marks {
        m.select_row(*id);
        key(m, ' ');
    }
    key(m, 'g');
    settle(m);
}

fn asked(m: &mut Model) -> Vec<(u32, String)> {
    std::mem::take(&mut m.out)
        .into_iter()
        .filter_map(|o| match o {
            Out::Req(Request::Diff { id, path, split: false, .. }) => Some((id, path)),
            _ => None,
        })
        .collect()
}

#[test]
fn grid_160x45() {
    let mut m = sample();
    open(&mut m, &[2, 3, 5, 6], 160, 45);
    snap("lazier__slop__tests__grid_160x45", &mut m, 160, 45);
}

#[test]
fn grid_80x24() {
    let mut m = sample();
    open(&mut m, &[], 80, 24);
    snap("lazier__slop__tests__grid_80x24", &mut m, 80, 24);
}

#[test]
fn the_tiles_fill_the_body_and_do_not_overlap() {
    for (w, h) in [(160, 43), (80, 22), (240, 60), (100, 30), (41, 60), (30, 8)] {
        let body = Rect::new(0, 1, w, h);
        for n in 1..=6 {
            let tiles = rects(body, n);
            assert_eq!(tiles.len(), n);
            let cells: u32 = tiles.iter().map(|r| r.area()).sum();
            assert_eq!(cells, body.area(), "{w}x{h} {n}");
            let apart = |i: usize| tiles[i + 1..].iter().all(|b| !tiles[i].intersects(*b));
            assert!((0..n).all(apart), "{w}x{h} {n}");
        }
    }
    let two = rects(Rect::new(0, 1, 160, 43), 2);
    assert_eq!(two[0].y, two[1].y, "two worktrees sit side by side");
}

#[test]
fn marks_choose_the_tiles_and_no_marks_show_every_agent() {
    let mut m = sample();
    open(&mut m, &[5, 2], 160, 45);
    assert_eq!(m.grid.ids, [2, 5]);
    key(&mut m, 'g');
    assert_eq!(m.screen, Screen::Board);
    code(&mut m, KeyCode::Esc);
    assert!(m.grid.marked.is_empty());
    key(&mut m, 'g');
    assert_eq!(m.grid.ids, [2, 3, 4, 5, 6, 7], "the main worktree has no agent");
    m.select_row(2);
    key(&mut m, ' ');
    key(&mut m, 'g');
    m.select_row(2);
    key(&mut m, ' ');
    key(&mut m, ' ');
    assert!(m.grid.marked.is_empty(), "space again clears the mark");
}

#[test]
fn the_tiles_keep_their_place_when_a_state_changes() {
    let mut m = sample();
    open(&mut m, &[], 160, 45);
    let before = m.grid.ids.clone();
    let state = Some(crate::agent::State::Error);
    m.take_events(6, vec![ev(0, state, "claude", "hook", "it broke")]);
    m.tick(NOW);
    assert_ne!(m.sorted().map(|r| r.id()).take(6).collect::<Vec<_>>(), before);
    assert_eq!(m.grid_page().ids, before);
}

#[test]
fn every_tile_on_the_page_asks_for_its_own_diff_once() {
    let mut m = sample();
    m.sync();
    m.out.clear();
    m.area = Rect::new(0, 0, 160, 45);
    key(&mut m, 'g');
    let mut ids: Vec<u32> = asked(&mut m).into_iter().map(|(id, _)| id).collect();
    ids.sort_unstable();
    assert_eq!(ids, [2, 3, 4, 5, 6, 7]);
    m.sync();
    assert!(asked(&mut m).is_empty());
    let files = vec![file("src/git/land.rs", 'A', "CW", 99, 0)];
    let s = summary(3, "merge-tree-check", 2, 1, files, Merge::Clean);
    m.update(crate::event::Msg::Slop(SlopMsg::Summary(Box::new(s))));
    assert_eq!(asked(&mut m), [(3, "src/git/land.rs".to_string())]);
}

#[test]
fn a_small_screen_shows_pages_and_reads_only_the_one_in_view() {
    let mut m = sample();
    m.area = Rect::new(0, 0, 80, 24);
    m.select_row(2);
    m.out.clear();
    key(&mut m, 'g');
    let page = m.grid_page();
    assert_eq!((page.ids.clone(), page.at, page.count), (vec![2, 3, 4, 5], 0, 2));
    assert_eq!(asked(&mut m).len(), 4);
    for _ in 0..4 {
        code(&mut m, KeyCode::Tab);
    }
    let page = m.grid_page();
    assert_eq!((page.ids, page.at), (vec![6, 7], 1));
    assert_eq!(asked(&mut m).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [6, 7]);
    code(&mut m, KeyCode::Tab);
    code(&mut m, KeyCode::Tab);
    assert_eq!((m.grid_current(), m.grid_page().at), (Some(2), 0), "it wraps");
}

#[test]
fn a_tile_follows_the_file_its_agent_edits_until_you_pick_one() {
    let mut m = sample();
    open(&mut m, &[2], 160, 45);
    let edit = |path: &str, tool_name: &str| {
        let mut e = tool(0, tool_name, path);
        e.path = Some(path.to_string());
        vec![e]
    };
    assert_eq!(m.tile_file(2).as_deref(), Some("src/ui/board.rs"), "no edit is known yet");
    m.take_events(2, edit("src/event.rs", "Edit"));
    assert_eq!(m.tile_file(2).as_deref(), Some("src/event.rs"));
    m.take_events(2, edit("src/main.rs", "Read"));
    m.take_events(2, edit("not/changed.rs", "Edit"));
    assert_eq!(m.tile_file(2).as_deref(), Some("src/event.rs"));
    key(&mut m, 'J');
    assert_eq!(m.tile_file(2).as_deref(), Some("src/main.rs"));
    m.take_events(2, edit("src/app.rs", "Edit"));
    assert_eq!(m.tile_file(2).as_deref(), Some("src/main.rs"), "your pick stays");
}

#[test]
fn enter_opens_focus_on_the_same_file_and_esc_comes_back_to_the_grid() {
    let mut m = sample();
    open(&mut m, &[3, 2], 160, 45);
    code(&mut m, KeyCode::Right);
    key(&mut m, 'J');
    code(&mut m, KeyCode::Enter);
    assert_eq!(m.screen, Screen::Focus(3));
    assert_eq!(m.picked_file(3).as_deref(), Some("src/app.rs"));
    code(&mut m, KeyCode::Esc);
    assert_eq!((m.screen, m.grid_current()), (Screen::Grid, Some(3)));
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board);
    code(&mut m, KeyCode::Enter);
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board, "from the board it goes back to the board");
}

#[test]
fn arrows_move_by_place_and_digits_pick_a_tile() {
    let mut m = sample();
    open(&mut m, &[2, 3, 4, 5], 160, 45);
    assert_eq!(m.grid_current(), Some(5), "the last marked row stays selected");
    code(&mut m, KeyCode::Up);
    assert_eq!(m.grid_current(), Some(3));
    code(&mut m, KeyCode::Left);
    code(&mut m, KeyCode::Down);
    assert_eq!(m.grid_current(), Some(4));
    code(&mut m, KeyCode::Down);
    assert_eq!(m.grid_current(), Some(4), "nothing is under the last line");
    key(&mut m, '1');
    assert_eq!(m.grid_current(), Some(2));
    key(&mut m, '6');
    assert_eq!(m.grid_current(), Some(2), "there is no tile 6");
}

#[test]
fn the_wheel_scrolls_the_tile_under_the_pointer_and_a_second_click_opens_it() {
    let mut m = sample();
    open(&mut m, &[2, 3, 4, 5], 100, 24);
    let path = m.tile_file(3).unwrap();
    let (x, y) = (90, 5);
    mouse(&mut m, MouseEventKind::ScrollDown, x, y);
    assert!(m.tile_scroll(3, &path) > 0);
    assert_eq!(m.grid_current(), Some(5), "the wheel does not move the selection");
    for _ in 0..50 {
        mouse(&mut m, MouseEventKind::ScrollDown, x, y);
    }
    let end = m.tile_scroll(3, &path);
    mouse(&mut m, MouseEventKind::ScrollUp, x, y);
    assert!(m.tile_scroll(3, &path) < end, "the scroll stops at the end of the diff");
    mouse(&mut m, MouseEventKind::Down(MouseButton::Left), x, y);
    assert_eq!((m.screen, m.grid_current()), (Screen::Grid, Some(3)));
    mouse(&mut m, MouseEventKind::Down(MouseButton::Left), x, y);
    assert_eq!(m.screen, Screen::Focus(3));
}

#[test]
fn a_removed_worktree_leaves_the_grid_and_a_new_one_joins_it() {
    let rows = |ids: &[u32]| {
        let one = |id: &u32| meta(*id, &format!("w{id}"), &format!("w{id}"), *id == 1);
        crate::event::Msg::Slop(SlopMsg::Rows(ids.iter().map(one).collect()))
    };
    let mut m = sample();
    m.update(rows(&[1, 2, 3]));
    key(&mut m, 'g');
    assert_eq!(m.grid.ids, [2, 3]);
    m.update(rows(&[1, 3, 4]));
    assert_eq!((m.screen, m.grid.ids.clone()), (Screen::Grid, vec![3, 4]));
    m.update(rows(&[1]));
    assert_eq!(m.screen, Screen::Board, "an empty grid closes");
    key(&mut m, 'g');
    assert_eq!(m.screen, Screen::Board);
    assert!(screen_text(&mut m, 160, 45).contains("no other worktree to show"));
}

#[test]
fn tiles_load_again_after_the_engine_restarts() {
    let mut m = sample();
    open(&mut m, &[2, 3], 160, 45);
    m.engine_restarted();
    m.sync();
    assert_eq!(asked(&mut m).len(), 2);
}

#[test]
fn a_tile_starts_at_the_first_change_and_a_binary_file_shows_its_note() {
    let mut m = sample();
    open(&mut m, &[4], 160, 45);
    let mut show = |text: &str| {
        m.engine_restarted();
        m.sync();
        let seq = std::mem::take(&mut m.out).into_iter().find_map(|o| match o {
            Out::Req(Request::Diff { seq, .. }) => Some(seq),
            _ => None,
        });
        let reply = DiffReply {
            id: 4,
            seq: seq.unwrap(),
            path: "README.md".into(),
            vs_base: text.into(),
            committed: String::new(),
            work: String::new(),
        };
        m.update(crate::event::Msg::Slop(SlopMsg::Diff(Box::new(reply))));
        let first = &m.tile_diff(4, "README.md").unwrap()[0];
        first.spans.iter().map(|s| s.content.as_ref()).collect::<String>()
    };
    let head = "diff --git a/README.md b/README.md\nindex 1..2 100644\n";
    let text = format!("{head}--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(show(&text), "@@ -1 +1 @@");
    assert!(show(&format!("{head}Binary files differ\n")).starts_with("diff --git"));
}

#[test]
fn a_larger_terminal_asks_for_the_tiles_that_now_fit() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut m = sample();
    open(&mut m, &[], 80, 24);
    m.out.clear();
    let wide = Terminal::new(TestBackend::new(160, 45)).unwrap();
    super::run::prepare(&wide, &mut m, NOW).unwrap();
    assert_eq!(asked(&mut m).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [6, 7]);
}

#[test]
fn the_highlight_stays_when_another_agent_needs_you() {
    let mut m = sample();
    m.area = Rect::new(0, 0, 160, 45);
    key(&mut m, 'g');
    let before = m.grid_current();
    let state = Some(crate::agent::State::Waiting);
    m.take_events(6, vec![ev(0, state, "claude", "hook", "which one?")]);
    m.tick(NOW);
    assert_eq!((m.grid_current(), m.selected), (before, before.unwrap()));
}

#[test]
fn a_tile_loads_until_its_summary_arrives() {
    let mut m = sample();
    open(&mut m, &[2], 100, 30);
    m.row_mut(2).unwrap().summary = None;
    let text = screen_text(&mut m, 100, 30);
    assert!(text.contains("loading…") && !text.contains("no changes"), "{text}");
}

#[test]
fn nothing_is_marked_before_the_first_rows() {
    let mut m = Model::new("/work".into(), sample().base, env(false));
    key(&mut m, ' ');
    key(&mut m, 'g');
    assert!(m.grid.marked.is_empty() && m.screen == Screen::Board);
}
