use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::agent_log::Kind;
use super::fixture::*;
use super::model::{HookState, Model, Overlay, Screen};
use crate::event::Msg;

pub fn snap(name: &str, m: &mut Model, w: u16, h: u16) {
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
    assert_eq!(m.row(6).unwrap().next_edge(NOW), Some(NOW - 40 + 60));
    assert_eq!(m.row(6).unwrap().kind(NOW + 20), Kind::Idle);
    assert_eq!(m.row(6).unwrap().kind(NOW + 19), Kind::Working);
    assert_eq!(m.row(6).unwrap().source(), "seen");
    assert_eq!(m.row(2).unwrap().source(), "hook");
    m.tick(NOW + 100);
    assert_eq!(m.sorted().map(|r| r.id()).collect::<Vec<_>>(), [2, 3, 4, 5, 6, 1, 7]);
}

#[test]
fn a_working_state_with_no_news_turns_idle_after_fifteen_minutes() {
    let mut m = sample();
    let last = m.row(5).unwrap().last_t();
    let r = m.row(5).unwrap();
    assert_eq!(r.kind(last + 899), Kind::Working);
    assert_eq!(r.next_edge(last + 899), Some(last + 900));
    assert_eq!(r.kind(last + 900), Kind::Idle);
    assert_eq!(r.next_edge(last + 900), None);
    assert!(!m.row(5).unwrap().kind(last + 900).busy());
    m.take_events(5, vec![ev(0, Some(crate::agent::State::Working), "codex", "report", "go")]);

    assert_eq!(m.row(5).unwrap().kind(last + 900), Kind::Working);
    assert_eq!(m.row(2).unwrap().kind(NOW + 86400), Kind::Waiting);
}

#[test]
fn a_stuck_working_row_wakes_the_loop_at_the_deadline() {
    let mut m = sample();
    let last = m.row(5).unwrap().last_t();
    m.now = last + 880;
    let marks = marks_of(&mut m, 160, 45);
    assert!(marks.next(m.now).is_some_and(|s| s <= 20));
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

fn debug_out(m: &mut Model) -> Vec<String> {
    std::mem::take(&mut m.out).iter().map(|o| format!("{o:?}")).collect()
}

fn debug_out_peek(m: &Model) -> Vec<String> {
    m.out.iter().map(|o| format!("{o:?}")).collect()
}

fn asked(m: &mut Model) -> Vec<String> {
    debug_out(m)
        .into_iter()
        .filter(|s| !s.starts_with("Req(Diff") && !s.starts_with("Req(Commits"))
        .collect()
}

#[test]
fn board_keys_move_open_and_ask() {
    let mut m = sample();
    assert_eq!(m.selected, 2);
    key(&mut m, 'j');
    assert_eq!(m.selected, 3);
    key(&mut m, 'k');
    key(&mut m, 'k');
    assert_eq!(m.selected, 2);
    code(&mut m, KeyCode::Down);
    code(&mut m, KeyCode::Up);
    assert_eq!(m.selected, 2);
    key(&mut m, 'J');
    assert_eq!(m.picked_file(2).as_deref(), Some("src/app.rs"));
    key(&mut m, 'K');
    assert_eq!(m.picked_file(2).as_deref(), Some("src/ui/board.rs"));
    code(&mut m, KeyCode::Enter);
    assert_eq!(m.screen, Screen::Focus(2));
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board);
    key(&mut m, 'L');
    assert_eq!(m.screen, Screen::Land);
    code(&mut m, KeyCode::Esc);
    key(&mut m, 'a');
    assert_eq!(m.screen, Screen::Agents);
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board);
    key(&mut m, 'q');
    assert!(m.quit);
}

#[test]
fn board_action_keys_send_the_right_requests() {
    let mut m = sample();
    m.out.clear();
    key(&mut m, 'r');
    let got = asked(&mut m);
    assert_eq!(got, ["Req(Rebase { id: 2, busy: true })"]);
    key(&mut m, 'R');
    assert_eq!(asked(&mut m), ["Req(RebaseAll { busy: [2, 5, 6] })"]);
    key(&mut m, 'l');
    assert!(matches!(m.overlay, Overlay::Confirm { .. }));
    assert!(asked(&mut m).is_empty());
    key(&mut m, 'y');
    assert_eq!(asked(&mut m), ["Req(Land { id: 2, busy: true })"]);
    m.select_row(3);
    key(&mut m, 'd');
    key(&mut m, 'y');
    assert_eq!(asked(&mut m), ["Req(Remove { id: 3, busy: false, force: false })"]);
    key(&mut m, 'l');
    key(&mut m, 'n');
    assert!(matches!(m.overlay, Overlay::None));
    assert!(asked(&mut m).is_empty());
}

#[test]
fn removing_the_main_worktree_is_refused_here() {
    let mut m = sample();
    m.select_row(1);
    key(&mut m, 'd');
    assert!(matches!(m.overlay, Overlay::None));
    assert_eq!(m.message.as_ref().map(|x| x.0), Some(false));
    assert!(asked(&mut m).is_empty());
}

#[test]
fn a_new_worktree_asks_for_a_name() {
    let mut m = sample();
    key(&mut m, 'n');
    for c in "fix-it".chars() {
        key(&mut m, c);
    }
    code(&mut m, KeyCode::Backspace);
    key(&mut m, 'x');
    code(&mut m, KeyCode::Enter);
    assert_eq!(
        asked(&mut m),
        ["Req(NewWorktree { name: \"fix-it\" })".replace("fix-it", "fix-ix")]
    );
    key(&mut m, 'n');
    key(&mut m, 'a');
    key(&mut m, ' ');
    code(&mut m, KeyCode::Enter);
    assert!(asked(&mut m).is_empty());
    assert_eq!(m.message.as_ref().map(|x| x.0), Some(false));
    key(&mut m, 'n');
    code(&mut m, KeyCode::Esc);
    assert!(matches!(m.overlay, Overlay::None));
}

#[test]
fn terminal_needs_tmux_and_a_pane() {
    let mut m = sample();
    m.out.clear();
    key(&mut m, 't');
    assert_eq!(m.message.as_ref().map(|x| x.0), Some(false));
    assert!(asked(&mut m).is_empty());
    m.env.in_tmux = true;
    key(&mut m, 't');
    assert_eq!(asked(&mut m), ["Req(TmuxSelect { pane: \"%4\" })"]);
    m.select_row(3);
    key(&mut m, 't');
    assert!(asked(&mut m).is_empty());
    assert!(m.message.as_ref().is_some_and(|x| !x.0 && x.1.contains("no tmux pane")));
}

#[test]
fn selecting_a_row_asks_for_its_diff_and_commits() {
    let mut m = sample();
    let got = debug_out(&mut m);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got.iter().any(|s| s.starts_with("Req(Commits(2))")));
    assert!(
        got.iter().any(|s| s.contains("path: \"src/ui/board.rs\"") && s.contains("split: false"))
    );
    m.sync();
    assert!(debug_out(&mut m).is_empty());
}

#[test]
fn an_old_diff_reply_is_dropped() {
    use crate::git::slop::{DiffReply, SlopMsg};
    let mut m = sample();
    m.sync();
    m.out.clear();
    key(&mut m, 'J');
    let mut seqs = debug_out(&mut m);
    seqs.retain(|s| s.contains("Diff"));
    assert_eq!(seqs.len(), 1);
    let old = DiffReply {
        id: 2,
        seq: 1,
        path: "src/ui/board.rs".into(),
        vs_base: "+old".into(),
        committed: String::new(),
        work: String::new(),
    };
    m.update(Msg::Slop(SlopMsg::Diff(Box::new(old))));
    assert!(m.diff.get(&(2, "src/app.rs".to_string(), false)).is_none());
}

#[test]
fn a_summary_for_a_gone_row_is_ignored() {
    use crate::git::slop::SlopMsg;
    let mut m = sample();
    let gone = summary(99, "x", 1, 0, vec![], crate::git::slop::Merge::Clean);
    assert!(m.update(Msg::Slop(SlopMsg::Summary(Box::new(gone)))));
    assert_eq!(m.rows.len(), 7);
}

#[test]
fn a_bell_rings_once_when_a_row_starts_to_wait() {
    use crate::agent::State;
    let mut m = sample();
    assert!(!m.bell);
    m.take_events(5, vec![ev(0, Some(State::Waiting), "codex", "report", "login")]);
    assert!(std::mem::take(&mut m.bell));
    m.take_events(5, vec![ev(0, Some(State::Waiting), "codex", "report", "login again")]);
    assert!(!m.bell);
    m.take_events(5, vec![ev(0, Some(State::Error), "codex", "report", "boom")]);
    assert!(std::mem::take(&mut m.bell));
    m.take_events(5, vec![ev(0, Some(State::Done), "codex", "report", "ok")]);
    assert!(!m.bell);
}

#[test]
fn the_first_load_does_not_ring() {
    use crate::agent::State;
    let base = m_base();
    let mut m = Model::new("/work/x".into(), base, env(false));
    m.update(Msg::Slop(crate::git::slop::SlopMsg::Rows(vec![meta(1, "x", "x", true)])));
    m.take_events(1, vec![ev(5, Some(State::Waiting), "claude", "hook", "ask")]);
    assert!(!m.bell);
}

fn m_base() -> crate::git::slop::BaseInfo {
    crate::git::slop::BaseInfo { name: "main".into(), id: "a".into(), short: "a".into() }
}

#[test]
fn only_key_presses_count() {
    use ratatui::crossterm::event::{KeyEventKind, KeyEventState};
    let mut m = sample();
    let mut release = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
    release.kind = KeyEventKind::Release;
    release.state = KeyEventState::NONE;
    assert!(!m.update(Msg::Key(release)));
    assert_eq!(m.selected, 2);
}

#[test]
fn the_help_window_opens_scrolls_and_closes() {
    let mut m = sample();
    key(&mut m, '?');
    assert!(matches!(m.overlay, Overlay::Help(0)));
    key(&mut m, 'j');
    assert!(matches!(m.overlay, Overlay::Help(1)));
    key(&mut m, 'x');
    assert!(matches!(m.overlay, Overlay::None));
}

#[test]
fn done_messages_show_the_last_piece_of_a_progress_line() {
    use crate::git::slop::{Done, Op, SlopMsg};
    let mut m = sample();
    let done = Done {
        op: Op::Rebase,
        id: Some(3),
        ok: true,
        refused: false,
        can_force: false,
        output: vec!["Rebasing (1/3)\rRebasing (3/3)".into()],
    };
    m.update(Msg::Slop(SlopMsg::Done(done)));
    assert_eq!(m.message, Some((true, "Rebasing (3/3)".to_string())));
}

fn open_focus(m: &mut Model, id: u32, w: u16, h: u16) {
    m.select_row(id);
    code(m, KeyCode::Enter);
    m.area = ratatui::layout::Rect::new(0, 0, w, h);
    settle(m);
}

#[test]
fn focus_160x45() {
    let mut m = sample();
    open_focus(&mut m, 2, 160, 45);
    snap("lazier__slop__tests__focus_160x45", &mut m, 160, 45);
}

#[test]
fn focus_80x24() {
    let mut m = sample();
    open_focus(&mut m, 2, 80, 24);
    snap("lazier__slop__tests__focus_80x24", &mut m, 80, 24);
}

#[test]
fn focus_keys_pick_files_and_hand_over() {
    use super::model::Out;
    let mut m = sample();
    open_focus(&mut m, 2, 160, 45);
    assert_eq!(m.screen, Screen::Focus(2));
    key(&mut m, 'j');
    key(&mut m, 'j');
    assert_eq!(m.picked_file(2).as_deref(), Some("src/event.rs"));
    key(&mut m, 'k');
    assert_eq!(m.picked_file(2).as_deref(), Some("src/app.rs"));
    m.out.clear();
    code(&mut m, KeyCode::Enter);
    let full: Vec<_> = m
        .out
        .iter()
        .filter_map(|o| if let Out::Full(p) = o { Some(p.clone()) } else { None })
        .collect();
    assert_eq!(full, [std::path::PathBuf::from("/work/slop-board")]);
}

#[test]
fn focus_asks_for_the_split_diff_and_copies_the_brief() {
    let mut m = sample();
    open_focus(&mut m, 2, 160, 45);
    m.out.clear();
    m.sync();
    key(&mut m, 'j');
    let got = debug_out(&mut m);
    assert!(got.iter().any(|s| s.contains("split: true") && s.contains("src/app.rs")), "{got:?}");
    settle(&mut m);
    m.out.clear();
    key(&mut m, 'b');
    assert!(debug_out_peek(&m).iter().any(|s| s.starts_with("Req(Brief(2))")));
    answer(&mut m);
    let copied = debug_out(&mut m);
    assert!(
        copied.iter().any(|s| s.starts_with("Req(Copy(\"Rebase the branch slop-board onto main")),
        "{copied:?}"
    );
    assert_eq!(m.message, Some((true, "brief copied".to_string())));
}

#[test]
fn focus_keys_land_rebase_and_terminal() {
    let mut m = sample();
    m.env.in_tmux = true;
    open_focus(&mut m, 2, 160, 45);
    m.out.clear();
    key(&mut m, 'r');
    key(&mut m, 't');
    key(&mut m, 'l');
    key(&mut m, 'y');
    assert_eq!(
        asked(&mut m),
        [
            "Req(Rebase { id: 2, busy: true })",
            "Req(TmuxSelect { pane: \"%4\" })",
            "Req(Land { id: 2, busy: true })"
        ]
    );
}

fn open_land(m: &mut Model, w: u16, h: u16) {
    m.select_row(3);
    key(m, 'L');
    m.area = ratatui::layout::Rect::new(0, 0, w, h);
    settle(m);
}

#[test]
fn land_160x45() {
    let mut m = sample();
    open_land(&mut m, 160, 45);
    key(&mut m, 'j');
    settle(&mut m);
    snap("lazier__slop__tests__land_160x45", &mut m, 160, 45);
}

#[test]
fn land_80x24() {
    let mut m = sample();
    open_land(&mut m, 80, 24);
    snap("lazier__slop__tests__land_80x24", &mut m, 80, 24);
}

#[test]
fn the_queue_and_its_verdicts() {
    use super::view::land_rows;
    let mut m = sample();
    open_land(&mut m, 160, 45);
    let rows = land_rows(&m);
    let ids: Vec<u32> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [3, 4, 7, 2, 5]);
    let say = |i: usize| rows[i].verdict.0.clone();
    assert_eq!(say(0), "ready after a rebase: r, then l.");
    assert_eq!(rows[0].up.0, "↓1 behind");
    assert_eq!(say(1), "clash with main in README.md: copy the brief (y).");
    assert!(say(2).starts_with("clash with main in bench/run.sh, bench/worktrees.sh"));
    assert_eq!(
        say(3),
        "wait: the agent asks you something. After #1 lands it can clash in src/app.rs."
    );
    assert_eq!(say(4), "wait: the agent works. After #4 lands it can clash in src/event.rs.");
    assert_eq!(rows[3].above.0, "▲ src/app.rs");
    assert_eq!(rows[0].above.0, "✓");
    assert_eq!(rows[1].base.0, "▲ README.md");
}

#[test]
fn land_keys_move_pick_and_act() {
    let mut m = sample();
    m.env.in_tmux = true;
    open_land(&mut m, 160, 45);
    assert_eq!(m.current(), Some(3));
    key(&mut m, 'j');
    assert_eq!(m.current(), Some(4));
    key(&mut m, 'J');
    assert_eq!(m.queue(), [3, 7, 4, 2, 5]);
    assert_eq!(m.current(), Some(4));
    key(&mut m, 'K');
    key(&mut m, 'K');
    assert_eq!(m.queue(), [4, 3, 7, 2, 5]);
    key(&mut m, 'K');
    assert_eq!(m.queue(), [4, 3, 7, 2, 5]);
    m.out.clear();
    key(&mut m, 'r');
    assert_eq!(asked(&mut m), ["Req(Rebase { id: 4, busy: false })"]);
    key(&mut m, 'R');
    assert_eq!(asked(&mut m), ["Req(RebaseAll { busy: [2, 5, 6] })"]);
    key(&mut m, 'l');
    key(&mut m, 'y');
    assert_eq!(asked(&mut m), ["Req(Land { id: 4, busy: false })"]);
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board);
}

#[test]
fn land_asks_for_the_conflict_and_the_brief_of_the_picked_row() {
    let mut m = sample();
    open_land(&mut m, 160, 45);
    key(&mut m, 'j');
    let got = debug_out_peek(&m);
    assert!(
        got.iter().any(|s| s.contains("Conflict { id: 4") && s.contains("README.md")),
        "{got:?}"
    );
    assert!(got.iter().any(|s| s.starts_with("Req(Brief(4))")), "{got:?}");
    settle(&mut m);
    assert!(m.conflict.get(&(4, "README.md".to_string())).is_some());
    assert!(m.brief_text(4).unwrap().contains("a clash in README.md"));
}

#[test]
fn y_copies_and_s_sends_the_brief() {
    let mut m = sample();
    open_land(&mut m, 160, 45);
    key(&mut m, 'j');
    settle(&mut m);
    key(&mut m, 'y');
    answer(&mut m);
    let got = debug_out(&mut m);
    assert!(
        got.iter()
            .any(|s| s.starts_with("Req(Copy(\"Rebase the branch docs-slop onto main (5444296).")),
        "{got:?}"
    );
    key(&mut m, 's');
    assert_eq!(m.message.as_ref().map(|x| x.0), Some(false));
    assert!(m.message.as_ref().unwrap().1.contains("not in tmux"));
    m.env.in_tmux = true;
    key(&mut m, 's');
    assert!(m.message.as_ref().unwrap().1.contains("no tmux pane"));
    code(&mut m, KeyCode::Esc);
    m.select_row(2);
    key(&mut m, 'L');
    assert_eq!(m.current(), Some(2));
    settle(&mut m);
    key(&mut m, 's');
    answer(&mut m);
    let got = debug_out(&mut m);
    assert!(
        got.iter()
            .any(|s| s
                .starts_with("Req(TmuxSend { pane: \"%4\", text: \"Rebase the branch slop-board")),
        "{got:?}"
    );
}

fn open_agents(m: &mut Model, w: u16, h: u16) {
    key(m, 'a');
    m.area = ratatui::layout::Rect::new(0, 0, w, h);
    settle(m);
}

fn with_hooks(name: &str) -> Model {
    let dir = temp_dir(name);
    let mut m = sample();
    m.env = env_in(&dir);
    m
}

fn show_home_paths(m: &mut Model) {
    for h in &mut m.hooks {
        let file = if h.agent == "codex" { "hooks.json" } else { "settings.json" };
        h.path = h.path.as_ref().map(|_| format!("/home/max/.{}/{file}", h.agent).into());
    }
}

#[test]
fn agents_160x45() {
    let mut m = with_hooks("snap-wide");
    open_agents(&mut m, 160, 45);
    show_home_paths(&mut m);
    snap("lazier__slop__tests__agents_160x45", &mut m, 160, 45);
}

#[test]
fn agents_80x24() {
    let mut m = with_hooks("snap-small");
    open_agents(&mut m, 80, 24);
    show_home_paths(&mut m);
    snap("lazier__slop__tests__agents_80x24", &mut m, 80, 24);
}

#[test]
fn the_install_message_counts_added_and_updated_hooks() {
    let path = std::path::Path::new("/h/x.json");
    assert_eq!(super::actions::installed_text("a", 7, 0, path), "a: added 7 hooks to /h/x.json");
    assert_eq!(super::actions::installed_text("a", 0, 7, path), "a: updated 7 hooks in /h/x.json");
    assert_eq!(
        super::actions::installed_text("a", 3, 4, path),
        "a: added 3 and updated 4 hooks in /h/x.json"
    );
}

#[test]
fn i_installs_the_hooks_of_the_picked_agent() {
    let mut m = with_hooks("install");
    open_agents(&mut m, 160, 45);
    assert!(m.hooks.iter().all(|h| matches!(h.state, HookState::Missing(_))));
    key(&mut m, 'j');
    code(&mut m, KeyCode::Tab);
    key(&mut m, 'j');
    key(&mut m, 'i');
    assert_eq!(m.hooks[1].state, HookState::Installed);
    assert!(matches!(m.hooks[0].state, HookState::Missing(_)));
    assert!(matches!(m.hooks[2].state, HookState::Missing(_)));
    assert!(m.message.as_ref().is_some_and(|x| x.0 && x.1.starts_with("codex: added 7 hooks")));
    key(&mut m, 'i');
    assert!(m.message.as_ref().is_some_and(|x| x.0 && x.1.contains("in place")));
}

#[test]
fn i_without_a_settings_path_says_so() {
    let mut m = sample();
    open_agents(&mut m, 160, 45);
    assert_eq!(m.hooks[0].state, HookState::NoPath);
    key(&mut m, 'i');
    assert!(m.message.as_ref().is_some_and(|x| !x.0 && x.1.contains("no settings file")));
}

#[test]
fn y_copies_the_claude_json_and_keys_move() {
    let mut m = sample();
    open_agents(&mut m, 160, 45);
    m.out.clear();
    key(&mut m, 'y');
    let got = debug_out_peek(&m);
    assert_eq!(got.len(), 1);
    assert!(got[0].starts_with("Req(Copy(\"{\\n  \\\"hooks\\\""), "{}", got[0]);
    key(&mut m, 'j');
    assert_eq!(m.agents_cur, 1);
    code(&mut m, KeyCode::Tab);
    assert_eq!(m.focus, 5);
    key(&mut m, 'j');
    assert_eq!(m.hooks_cur, 1);
    code(&mut m, KeyCode::Tab);
    assert_eq!(m.focus, 1);
    code(&mut m, KeyCode::Esc);
    assert_eq!(m.screen, Screen::Board);
}

pub fn mouse(m: &mut Model, kind: MouseEventKind, x: u16, y: u16) {
    let ev = MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE };
    m.update(Msg::Mouse(ev));
}

fn click(m: &mut Model, x: u16, y: u16) {
    mouse(m, MouseEventKind::Down(MouseButton::Left), x, y);
}

fn rect_of(m: &Model, id: u8) -> ratatui::layout::Rect {
    super::layout::find(m, id).unwrap()
}

#[test]
fn a_click_focuses_the_panel_and_selects_the_row() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    let list = rect_of(&m, 1);
    click(&mut m, list.x + 5, list.y + 1 + 3 * 3 + 1);
    assert_eq!(m.focus, 1);
    assert_eq!(m.selected, m.row_ids()[3]);
    assert!(m.pinned);
    m.select_row(2);
    let changes = rect_of(&m, 3);
    settle(&mut m);
    click(&mut m, changes.x + 3, changes.y + 2);
    assert_eq!(m.focus, 3);
    assert_eq!(
        m.picked_file(2).as_deref(),
        m.row(2).and_then(|r| r.summary.as_ref()).map(|s| s.files[1].path.as_str())
    );
    let diff = rect_of(&m, 0);
    click(&mut m, diff.x + 3, diff.y + 2);
    assert_eq!(m.focus, 0);
}

#[test]
fn a_second_click_on_the_selected_row_opens_focus() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    let list = rect_of(&m, 1);
    let y = list.y + 1 + 3 * 2 + 1;
    click(&mut m, list.x + 5, y);
    assert_eq!(m.screen, Screen::Board);
    let third = m.row_ids()[2];
    assert_eq!(m.selected, third);
    click(&mut m, list.x + 5, y);
    assert_eq!(m.screen, Screen::Focus(third));
}

#[test]
fn a_click_outside_the_rows_or_panels_changes_nothing() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    let before = m.selected;
    let list = rect_of(&m, 1);
    click(&mut m, list.x + 5, list.y + 1 + 3 * 7 + 1);
    assert_eq!(m.selected, before);
    click(&mut m, 0, 0);
    click(&mut m, 159, 44);
    assert_eq!(m.screen, Screen::Board);
}

#[test]
fn the_wheel_moves_a_list_and_scrolls_the_diff_under_the_pointer() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    settle(&mut m);
    let list = rect_of(&m, 1);
    mouse(&mut m, MouseEventKind::ScrollDown, list.x + 4, list.y + 2);
    assert_eq!(m.selected, 3);
    mouse(&mut m, MouseEventKind::ScrollUp, list.x + 4, list.y + 2);
    assert_eq!(m.selected, 2);
    assert_eq!(m.focus, 1);
    let diff = rect_of(&m, 0);
    let before = m.scroll[0];
    mouse(&mut m, MouseEventKind::ScrollDown, diff.x + 3, diff.y + 3);
    assert!(m.scroll[0] >= before);
    assert_eq!(m.focus, 1);
}

#[test]
fn the_wheel_scrolls_the_help_window_and_nothing_else_under_a_prompt() {
    let mut m = sample();
    key(&mut m, '?');
    mouse(&mut m, MouseEventKind::ScrollDown, 10, 10);
    assert!(matches!(m.overlay, Overlay::Help(3)));
    key(&mut m, 'x');
    key(&mut m, 'n');
    let list = rect_of(&m, 1);
    click(&mut m, list.x + 5, list.y + 1 + 3 * 3 + 1);
    assert_eq!(m.selected, 2);
    assert!(matches!(m.overlay, Overlay::Input { .. }));
}

#[test]
fn mouse_on_the_land_and_agents_screens() {
    let mut m = sample();
    m.select_row(3);
    key(&mut m, 'L');
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    let q = rect_of(&m, 1);
    click(&mut m, q.x + 4, q.y + 2 + 2 * 2);
    assert_eq!(m.land_cur, 2);
    mouse(&mut m, MouseEventKind::ScrollUp, q.x + 4, q.y + 3);
    assert_eq!(m.land_cur, 1);
    let brief = rect_of(&m, 4);
    click(&mut m, brief.x + 2, brief.y + 2);
    assert_eq!(m.focus, 4);
    code(&mut m, KeyCode::Esc);
    let mut m = with_hooks("mouse");
    open_agents(&mut m, 160, 45);
    let hooks = rect_of(&m, 5);
    click(&mut m, hooks.x + 3, hooks.y + 1 + 23);
    assert_eq!((m.focus, m.hooks_cur), (5, 2));
    let rows = rect_of(&m, 1);
    click(&mut m, rows.x + 3, rows.y + 2 + 3);
    assert_eq!((m.focus, m.agents_cur), (1, 3));
}

#[test]
fn mouse_on_the_focus_screen_picks_a_file() {
    let mut m = sample();
    open_focus(&mut m, 2, 160, 45);
    let files = rect_of(&m, 4);
    click(&mut m, files.x + 3, files.y + 2 + 2);
    assert_eq!(m.focus, 4);
    assert_eq!(m.picked_file(2).as_deref(), Some("src/event.rs"));
}

#[test]
fn a_click_on_the_small_screen_list_selects() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 80, 24);
    let list = rect_of(&m, 1);
    click(&mut m, list.x + 5, list.y + 3);
    assert_eq!(m.focus, 1);
    assert!(m.pinned);
}

#[test]
fn the_loop_wakes_for_the_next_visible_change_only() {
    let mut m = sample();
    let marks = marks_of(&mut m, 160, 45);
    let wait = marks.next(NOW).unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    let again = marks.next(NOW + wait).unwrap();
    assert!(again >= 1);
}

#[test]
fn a_screen_without_ages_or_sparklines_has_no_deadline() {
    let mut m = sample();
    m.rows.clear();
    m.order.clear();
    m.overlay = Overlay::Help(0);
    m.screen = Screen::Agents;
    let marks = marks_of(&mut m, 80, 24);
    assert_eq!(marks.next(NOW), None);
}

#[test]
fn no_size_makes_the_screens_panic() {
    for (w, h) in [(0, 0), (1, 1), (3, 2), (20, 5), (40, 10), (80, 12)] {
        let screens = [Screen::Board, Screen::Focus(2), Screen::Land, Screen::Agents, Screen::Grid];
        for screen in screens {
            let mut m = sample();
            m.go_grid();
            m.screen = screen;
            m.area = ratatui::layout::Rect::new(0, 0, w, h);
            let _ = marks_of(&mut m, w, h);
            for c in "jkJKlLrRtbyi?0123456\t g".chars() {
                key(&mut m, c);
                let _ = marks_of(&mut m, w, h);
                m.overlay = Overlay::None;
            }
        }
    }
}

fn refused_remove(id: u32) -> Msg {
    use crate::git::slop::{Done, Op, SlopMsg};
    let output = vec!["it has changes".to_string()];
    let done =
        Done { op: Op::Remove, id: Some(id), ok: false, refused: true, can_force: true, output };
    Msg::Slop(SlopMsg::Done(done))
}

#[test]
fn a_failed_remove_asks_for_force_with_f() {
    let mut m = sample();
    m.update(refused_remove(3));
    assert!(matches!(m.overlay, Overlay::Confirm { armed: false, .. }));
    m.arm();
    key(&mut m, 'f');
    assert_eq!(asked(&mut m), ["Req(Remove { id: 3, busy: false, force: true })"]);
}

#[test]
fn the_land_prompt_names_the_worktree_that_has_the_base() {
    let mut m = sample();
    m.select_row(2);
    key(&mut m, 'l');
    let Overlay::Confirm { text, .. } = &m.overlay else { panic!("no prompt") };
    let holder = m.row(1).unwrap().meta.path.to_string_lossy().into_owned();
    assert!(text.contains("files of the worktree with main checked out change"), "{text}");
    assert!(text.lines().last().unwrap().ends_with(&holder), "{text}");
    assert!(text.lines().count() <= 5, "{text}");
}

#[test]
fn the_force_prompt_lists_every_reason() {
    use crate::git::slop::{Done, Op, SlopMsg};
    let mut m = sample();
    let output = vec!["uncommitted changes".to_string(), "1 commit not on main".to_string()];
    let done =
        Done { op: Op::Remove, id: Some(3), ok: false, refused: true, can_force: true, output };
    m.update(Msg::Slop(SlopMsg::Done(done)));
    let Overlay::Confirm { text, .. } = &m.overlay else { panic!("no prompt") };
    assert_eq!(
        text,
        "uncommitted changes · 1 commit not on main\nRemove it anyway and drop the branch?"
    );
}

#[test]
fn a_double_tap_of_y_never_forces_a_remove() {
    for gap in [0, 100, 300] {
        let mut m = sample();
        m.select_row(3);
        key(&mut m, 'd');
        m.out.clear();
        key(&mut m, 'y');
        assert_eq!(asked(&mut m), ["Req(Remove { id: 3, busy: false, force: false })"], "{gap}");
        m.update(refused_remove(3));
        key(&mut m, 'y');
        m.arm();
        key(&mut m, 'y');
        key(&mut m, 'j');
        key(&mut m, '\n');
        assert!(asked(&mut m).is_empty(), "{gap}");
        assert!(matches!(m.overlay, Overlay::Confirm { .. }));
        key(&mut m, 'n');
        assert!(matches!(m.overlay, Overlay::None));
    }
}

#[test]
fn a_keys_sent_before_the_force_prompt_is_drawn_cannot_answer_it() {
    let mut m = sample();
    m.update(refused_remove(3));
    key(&mut m, 'f');
    assert!(asked(&mut m).is_empty());
    assert!(matches!(m.overlay, Overlay::Confirm { .. }));
}

#[test]
fn a_late_done_waits_while_a_name_is_typed() {
    let mut m = sample();
    key(&mut m, 'n');
    key(&mut m, 'a');
    m.update(refused_remove(3));
    assert!(matches!(m.overlay, Overlay::Input { .. }));
    key(&mut m, 'y');
    key(&mut m, 'f');
    assert!(matches!(&m.overlay, Overlay::Input { buf, .. } if buf == "ayf"));
    assert!(asked(&mut m).is_empty());
    code(&mut m, KeyCode::Esc);
    assert!(matches!(m.overlay, Overlay::Confirm { armed: false, .. }));
}

#[test]
fn a_late_done_waits_while_help_is_open() {
    let mut m = sample();
    key(&mut m, '?');
    m.update(refused_remove(3));
    assert!(matches!(m.overlay, Overlay::Help(_)));
    key(&mut m, 'y');
    assert!(matches!(m.overlay, Overlay::Confirm { .. }));
}

#[test]
fn control_and_alt_keys_do_not_answer_or_type() {
    let mut m = sample();
    key(&mut m, 'l');
    let ctrl = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL);
    m.update(Msg::Key(ctrl));
    assert!(matches!(m.overlay, Overlay::Confirm { .. }));
    let alt = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::ALT);
    m.update(Msg::Key(alt));
    assert!(matches!(m.overlay, Overlay::Confirm { .. }));
    key(&mut m, 'n');
    key(&mut m, 'n');
    m.update(Msg::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)));
    assert!(matches!(&m.overlay, Overlay::Input { buf, .. } if buf.is_empty()));
}

#[test]
fn commits_come_back_after_the_engine_restarts() {
    use crate::git::slop::SlopMsg;
    let mut m = sample();
    key(&mut m, 'L');
    code(&mut m, KeyCode::Esc);
    m.select_row(2);
    m.sync();
    m.out.clear();
    m.engine_restarted();
    m.sync();
    m.out.clear();
    let metas = (1..=7).map(|i| meta(i, &name_of(i), &name_of(i), i == 1)).collect();
    m.update(Msg::Slop(SlopMsg::Rows(metas)));
    m.out.clear();
    m.sync();
    assert!(m.out.is_empty());
    let s = summary(2, "slop-board", 3, 0, vec![], crate::git::slop::Merge::Clean);
    m.update(Msg::Slop(SlopMsg::Summary(Box::new(s))));
    settle(&mut m);
    assert!(m.commits_of(2).is_some_and(|c| !c.is_empty()));
}

fn name_of(i: u32) -> String {
    let names = ["lazier", "slop-board", "merge-tree-check", "docs-slop", "watcher-ids"];
    let more = ["inotify-fallback", "bench-worktrees"];
    names.iter().chain(more.iter()).nth(i as usize - 1).unwrap().to_string()
}

#[test]
fn git_is_found_on_this_machine() {
    assert!(super::git_found());
}

fn done_of(op: crate::git::slop::Op, id: Option<u32>) -> Msg {
    let done = crate::git::slop::Done {
        op,
        id,
        ok: true,
        refused: false,
        can_force: false,
        output: Vec::new(),
    };
    Msg::Slop(crate::git::slop::SlopMsg::Done(done))
}

#[test]
fn enter_waits_while_a_land_rebase_or_remove_runs() {
    use crate::git::slop::Op;
    let mut m = sample();
    open_focus(&mut m, 3, 160, 45);
    key(&mut m, 'r');
    m.out.clear();
    code(&mut m, KeyCode::Enter);
    assert!(m.out.is_empty());
    assert_eq!(m.message, Some((false, "an action runs; wait".to_string())));
    m.update(done_of(Op::Rebase, Some(3)));
    code(&mut m, KeyCode::Enter);
    assert!(m.out.iter().any(|o| matches!(o, super::model::Out::Full(_))));
}

#[test]
fn a_rebase_all_holds_enter_until_its_last_result() {
    use crate::git::slop::Op;
    let mut m = sample();
    open_focus(&mut m, 3, 160, 45);
    key(&mut m, 'a');
    code(&mut m, KeyCode::Esc);
    code(&mut m, KeyCode::Esc);
    key(&mut m, 'R');
    m.update(done_of(Op::Rebase, Some(3)));
    assert!(m.action_runs());
    m.update(done_of(Op::RebaseAll, None));
    assert!(!m.action_runs());
}

#[test]
fn a_repaint_clears_the_screen_and_the_next_frame_draws_all_of_it() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut m = sample();
    settle(&mut m);
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    m.area = ratatui::layout::Rect::new(0, 0, 80, 24);
    let marks = super::time::Marks::default();
    t.draw(|f| super::view::render(f, &m, &marks)).unwrap();
    let first = t.backend().to_string();
    super::run::repaint(&mut t).unwrap();
    assert!(t.backend().to_string().trim().lines().all(|l| l.trim_matches(['"', ' ']).is_empty()));
    t.draw(|f| super::view::render(f, &m, &marks)).unwrap();
    assert_eq!(t.backend().to_string(), first);
}

#[test]
fn the_hook_pane_lists_each_event_and_what_it_means() {
    let mut m = with_hooks("events");
    open_agents(&mut m, 160, 45);
    let (lines, starts) = super::view::hook_lines_for_test(&m);
    let text: Vec<String> = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>())
        .collect();
    assert_eq!(starts, [0, 13, 23]);
    assert!(text.iter().any(|l| l.contains("PermissionRequest") && l.contains("waiting")));
    assert!(text.iter().any(|l| l.contains("BeforeAgent") && l.contains("working")));
    assert!(text.iter().any(|l| l.contains("SessionEnd") && l.contains("exited")));
}

#[test]
fn j_on_the_hook_pane_scrolls_to_the_agent_and_the_wheel_scrolls() {
    let mut m = with_hooks("scroll");
    open_agents(&mut m, 80, 24);
    code(&mut m, KeyCode::Tab);
    key(&mut m, 'j');
    assert_eq!(m.hooks_cur, 1);
    assert!(m.scroll[5] > 0);
    let before = m.scroll[5];
    let r = rect_of(&m, 5);
    mouse(&mut m, MouseEventKind::ScrollDown, r.x + 3, r.y + 2);
    assert!(m.scroll[5] >= before);
    mouse(&mut m, MouseEventKind::ScrollUp, r.x + 3, r.y + 2);
    mouse(&mut m, MouseEventKind::ScrollUp, r.x + 3, r.y + 2);
    assert!(m.scroll[5] <= before);
}

pub fn screen_text(m: &mut Model, w: u16, h: u16) -> String {
    settle(m);
    draw(m, w, h).backend().to_string()
}

fn gone_model() -> Model {
    let mut m = sample();
    m.row_mut(6).unwrap().meta.prunable = true;
    m.row_mut(6).unwrap().summary = None;
    m
}

#[test]
fn a_row_with_no_folder_says_so_on_the_board_and_in_focus() {
    let mut m = gone_model();
    let board = screen_text(&mut m, 160, 45);
    assert!(board.contains("folder missing"), "{board}");
    m.select_row(6);
    let board = screen_text(&mut m, 160, 45);
    assert!(board.contains("folder missing: run git worktree prune"));
    assert!(!board.contains("no changes against the base"));
    code(&mut m, KeyCode::Enter);
    let focus = screen_text(&mut m, 160, 45);
    assert!(focus.contains("folder missing: run git worktree prune"));
    assert!(!focus.contains("no changes against the base"));
    let small = screen_text(&mut m, 80, 24);
    assert!(small.contains("folder missing"));
}

fn last_line(m: &mut Model, w: u16, h: u16) -> String {
    let text = screen_text(m, w, h);
    text.lines().last().unwrap().to_string()
}

#[test]
fn the_keys_hint_stays_on_the_bar_at_80x24_on_every_screen() {
    for screen in ['b', 'f', 'l', 'a', 'g'] {
        let mut m = sample();
        match screen {
            'f' => open_focus(&mut m, 2, 80, 24),
            'l' => open_land(&mut m, 80, 24),
            'a' => open_agents(&mut m, 80, 24),
            'g' => key(&mut m, 'g'),
            _ => {}
        }
        let bar = last_line(&mut m, 80, 24);
        assert!(bar.contains("Keys: ?"), "{screen} {bar}");
    }
}

#[test]
fn a_wide_bar_keeps_the_order_and_a_narrow_one_puts_the_keys_hint_first() {
    let mut m = sample();
    let wide = last_line(&mut m, 160, 45);
    assert!(wide.contains("\"Focus: <enter>"), "{wide}");
    let narrow = last_line(&mut m, 80, 24);
    assert!(narrow.contains("\"Keys: ? | Focus"), "{narrow}");
}

#[test]
fn a_long_path_keeps_the_counts_in_the_header() {
    let mut m = sample();
    m.root = std::path::PathBuf::from(
        "/very/long/path/to/some/project/with/deep/folders/inside/it/lazier-repo",
    );
    for (w, h) in [(100, 30), (80, 24)] {
        let text = screen_text(&mut m, w, h);
        let head = text.lines().next().unwrap();
        assert!(head.contains("need you"), "{head}");
        assert!(head.contains("clashes"), "{head}");
        assert!(head.contains("…"), "{head}");
    }
}

#[test]
fn cut_middle_keeps_the_end_of_a_path() {
    use super::view::cut_middle;
    assert_eq!(cut_middle("/a/b/c/lazier", 20), "/a/b/c/lazier");
    let cut = cut_middle("/home/max/work/lazier-repo", 12);
    assert_eq!(cut, "/ho…ier-repo");
    assert_eq!(cut.chars().count(), 12);
}

#[test]
fn the_land_conflict_shows_the_base_and_the_branch_on_the_markers() {
    let mut m = sample();
    open_land(&mut m, 160, 45);
    key(&mut m, 'j');
    let text = screen_text(&mut m, 160, 45);
    assert!(text.contains("<<<<<<< main"), "{text}");
    assert!(text.contains(">>>>>>> docs-slop"), "{text}");
}

#[test]
fn land_on_the_base_row_is_refused_before_the_confirm() {
    let mut m = sample();
    m.select_row(1);
    key(&mut m, 'l');
    assert!(matches!(m.overlay, Overlay::None));
    assert!(m.message.as_ref().is_some_and(|x| !x.0 && x.1.contains("base branch")));
    open_focus(&mut m, 1, 160, 45);
    key(&mut m, 'l');
    assert!(matches!(m.overlay, Overlay::None));
}

#[test]
fn a_detached_worktree_says_detached_at_the_short_id() {
    let mut m = sample();
    {
        let r = m.row_mut(3).unwrap();
        r.meta.branch = None;
        r.summary.as_mut().unwrap().branch = None;
        r.summary.as_mut().unwrap().head = "abcdef0123456".to_string();
    }
    open_focus(&mut m, 3, 200, 45);
    let text = screen_text(&mut m, 200, 45);
    let head = text.lines().next().unwrap();
    assert!(head.contains("detached at abcdef0"), "{head}");
    assert!(!head.contains("branch "), "{head}");
}

#[test]
fn a_session_without_an_id_shows_no_session_word() {
    let mut m = sample();
    open_focus(&mut m, 5, 160, 45);
    let text = screen_text(&mut m, 160, 45);
    assert!(text.contains("codex"), "{text}");
    assert!(!text.contains("session code"), "{text}");
    let mut m = sample();
    open_focus(&mut m, 2, 160, 45);
    assert!(screen_text(&mut m, 160, 45).contains("session 4f1c"));
}

#[test]
fn the_banner_keeps_a_space_between_the_agent_and_the_message() {
    let mut m = sample();
    let mut e = ev(0, Some(crate::agent::State::Waiting), "codex", "report", "approve");
    e.session = None;
    m.take_events(5, vec![e]);
    open_focus(&mut m, 5, 160, 45);
    let text = screen_text(&mut m, 160, 45);
    assert!(text.contains("codex approve"), "{text}");
}

#[test]
fn counts_use_the_singular_for_one() {
    let mut m = sample();
    m.row_mut(2).unwrap().log.sessions[0].tools = 1;
    m.row_mut(2).unwrap().log.sessions[0].subs = 1;
    open_focus(&mut m, 2, 160, 45);
    let text = screen_text(&mut m, 160, 45);
    assert!(
        text.contains("1 tool call ")
            || text.contains("1 tool call·")
            || text.contains("1 tool call "),
        "{text}"
    );
    assert!(!text.contains("1 tool calls"));
    assert!(text.contains("1 subagent run"));
    assert!(!text.contains("1 subagent runs"));
}

#[test]
fn the_clash_grid_says_how_many_columns_it_cut() {
    let m = sample();
    let wide: Vec<String> = super::view::grid_lines_for_test(&m, 60);
    assert!(!wide[0].contains('+'), "{}", wide[0]);
    let narrow = super::view::grid_lines_for_test(&m, 30);
    assert!(narrow[0].contains("+"), "{}", narrow[0]);
    assert!(narrow.iter().all(|l| l.chars().count() <= 30), "{narrow:?}");
}

#[test]
fn a_long_event_line_in_agents_ends_with_an_ellipsis() {
    let mut m = sample();
    open_agents(&mut m, 80, 24);
    key(&mut m, 'j');
    code(&mut m, KeyCode::Tab);
    m.lower = 4;
    let text = screen_text(&mut m, 160, 45);
    let line = text.lines().find(|l| l.contains("\"t\":") && l.contains('…'));
    assert!(line.is_some(), "{text}");
}

#[test]
fn only_the_newest_fifty_sessions_are_kept() {
    let mut m = sample();
    let log = &mut m.row_mut(2).unwrap().log;
    for i in 0..80u64 {
        let mut e = ev(100 - i.min(99), Some(crate::agent::State::Working), "claude", "hook", "x");
        e.session = Some(format!("s{i:03}"));
        log.apply(vec![e]);
    }
    assert_eq!(log.sessions.len(), 50);
    assert!(log.sessions.iter().any(|s| s.id == "s079"));
    assert!(log.sessions.iter().all(|s| s.id != "s000"));
}

#[test]
fn a_mouse_move_does_not_redraw_or_change_anything() {
    let mut m = sample();
    let before = (m.selected, m.focus, m.scroll);
    for kind in [
        MouseEventKind::Moved,
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Right),
    ] {
        let ev = MouseEvent { kind, column: 10, row: 10, modifiers: KeyModifiers::NONE };
        assert!(!m.update(Msg::Mouse(ev)), "{kind:?}");
    }
    assert_eq!(before, (m.selected, m.focus, m.scroll));
    let ev = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 5,
        row: 5,
        modifiers: KeyModifiers::NONE,
    };
    assert!(m.update(Msg::Mouse(ev)));
}

#[test]
fn the_clash_count_matches_the_clash_lines() {
    let m = sample();
    let lines = super::view::clash_count_pair(&m);
    assert_eq!(lines.0, lines.1);
    assert_eq!(lines.0, 6);
}

#[test]
fn the_clash_pane_scrolls_through_a_long_list() {
    let mut m = sample();
    m.area = ratatui::layout::Rect::new(0, 0, 160, 45);
    let paths: Vec<String> = (0..60).map(|i| format!("src/file{i:02}.rs")).collect();
    let over = crate::git::slop::Overlap { a: 2, b: 5, paths };
    m.update(Msg::Slop(crate::git::slop::SlopMsg::Overlap(vec![over])));
    let top = screen_text(&mut m, 160, 45);
    assert!(top.contains("file00.rs") && !top.contains("file59.rs"));
    m.focus = 4;
    for _ in 0..100 {
        key(&mut m, 'j');
    }
    let low = screen_text(&mut m, 160, 45);
    assert!(low.contains("file59.rs"), "{low}");
    assert!(!low.contains("file00.rs"));
}

#[test]
fn hidden_labels_do_not_set_the_deadline() {
    let mut m = sample();
    let mut items = vec![];
    for i in 0..3u64 {
        items.push(super::view::Item::at(NOW - 3 - i, "new"));
    }
    for i in 0..100u64 {
        items.push(super::view::Item::at(NOW - 200_000 - i * 100, "old"));
    }
    m.scroll[2] = 0;
    let shown = super::view::item_deadline(&m, &items, 200);
    m.scroll[2] = 3;
    let hidden = super::view::item_deadline(&m, &items, 200);
    assert_eq!(shown, Some(1));
    assert!(hidden.is_none_or(|s| s > 60), "{hidden:?}");
}

#[test]
#[cfg(not(windows))]
fn the_panic_cleanup_writes_the_mouse_off_codes() {
    let mut out = Vec::new();
    super::run::mouse_off(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[?1000l"), "{text:?}");
    assert!(text.contains("\x1b[?1006l"), "{text:?}");
}

#[test]
fn a_row_with_no_folder_keeps_its_branch_in_the_focus_header() {
    let mut m = sample();
    {
        let r = m.row_mut(3).unwrap();
        r.meta.prunable = true;
        let s = r.summary.as_mut().unwrap();
        s.branch = None;
        s.head = String::new();
    }
    open_focus(&mut m, 3, 200, 45);
    let text = screen_text(&mut m, 200, 45);
    let head = text.lines().next().unwrap();
    assert!(head.contains("branch merge-tree-check"), "{head}");
    assert!(!head.contains("detached"), "{head}");
}

#[test]
fn the_header_says_one_agent_for_one() {
    let mut m = sample();
    let head = screen_text(&mut m, 160, 45).lines().next().unwrap().to_string();
    assert!(head.contains("6 agents"), "{head}");
    m.rows.retain(|r| r.id() == 5);
    m.selected = 5;
    let head = screen_text(&mut m, 160, 45).lines().next().unwrap().to_string();
    assert!(head.contains("1 agent ") && !head.contains("1 agents"), "{head}");
}

#[test]
fn the_waiting_banner_offers_the_terminal_only_when_t_can_work() {
    for (w, h) in [(160, 45), (80, 24)] {
        let mut m = sample();
        m.env.in_tmux = true;
        open_focus(&mut m, 2, w, h);
        let text = screen_text(&mut m, w, h);
        assert!(text.contains("Go to its terminal: t"), "{w}x{h}\n{text}");
        let mut m = sample();
        open_focus(&mut m, 2, w, h);
        assert!(!screen_text(&mut m, w, h).contains("Go to its terminal"));
        let mut m = sample();
        m.env.in_tmux = true;
        open_focus(&mut m, 5, w, h);
        m.row_mut(5).unwrap().log.pane = None;
        assert!(!screen_text(&mut m, w, h).contains("Go to its terminal"));
    }
}

#[test]
fn the_board_header_names_its_sort_when_it_fits() {
    let mut m = sample();
    let wide = screen_text(&mut m, 160, 45);
    assert!(wide.lines().next().unwrap().contains("sort: needs you first"));
    let small = screen_text(&mut m, 80, 24);
    assert!(!small.lines().next().unwrap().contains("sort:"));
    assert!(small.lines().next().unwrap().contains("6 clashes"));
}

#[test]
fn the_land_screen_lists_rows_that_are_not_in_the_queue() {
    let mut m = sample();
    let full = super::view::not_queued_text(&m, 200).unwrap();
    assert_eq!(full, "Not in the queue: inotify-fallback (working)");
    m.row_mut(6).unwrap().summary.as_mut().unwrap().behind = 4;
    let behind = super::view::not_queued_text(&m, 200).unwrap();
    assert_eq!(behind, "Not in the queue: inotify-fallback (working, 4 behind)");
    let cut = super::view::not_queued_text(&m, 30).unwrap();
    assert!(cut.ends_with('…') && cut.chars().count() <= 30, "{cut}");
    m.row_mut(6).unwrap().summary.as_mut().unwrap().ahead = 1;
    assert_eq!(super::view::not_queued_text(&m, 200), None);
}

#[test]
fn the_after_panel_shows_only_where_it_fits_and_takes_no_focus() {
    let mut m = sample();
    open_land(&mut m, 160, 45);
    let text = screen_text(&mut m, 160, 45);
    assert!(text.contains("[5]─After a branch lands"));
    assert!(text.contains("Rebase the clean rows that are behind with R."));
    key(&mut m, '5');
    assert_eq!(m.focus, 1);
    for (w, h) in [(80, 24), (120, 30)] {
        let mut m = sample();
        open_land(&mut m, w, h);
        let text = screen_text(&mut m, w, h);
        assert!(!text.contains("After a branch lands"), "{w}x{h}");
    }
}

#[test]
fn the_selected_row_keeps_the_state_and_mark_colors() {
    use ratatui::style::Color;
    let mut m = sample();
    m.select_row(2);
    key(&mut m, ' ');
    let t = draw(&mut m, 160, 45);
    let buf = t.backend().buffer();
    let line: String = (0..160).map(|x| buf[(x, 2)].symbol()).collect();
    let at = |word: &str| {
        let x = line[..line.find(word).unwrap()].chars().count() as u16;
        buf[(x, 2)].bg
    };
    assert_eq!(at("WAITING"), Color::Yellow);
    assert_eq!(at("S slop-board"), Color::Cyan);
    assert_eq!(at("slop-board"), super::view::selected_bg(true));
}
