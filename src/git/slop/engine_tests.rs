use std::sync::mpsc::channel;
use std::time::Duration;

use super::engine::{Engine, agent_file};
use super::tests::{Fix, commit_in, git_in, write_in};
use super::types::*;
use super::view_tests::{View, boot};

#[test]
fn the_first_messages_list_every_row_with_a_summary() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let inner = fix.nested("inner");
    commit_in(&feat, "a.txt", "1\n2\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    assert_eq!(view.rows.len(), 3);
    assert!(view.rows[0].main);
    let id = view.id_of(&feat);
    assert_eq!((view.sums[&id].ahead, view.sums[&id].files.len()), (1, 1));
    assert_eq!(view.sums[&id].merge, Merge::Clean);
    assert_eq!(view.sums[&view.id_of(&inner)].ahead, 0);
    assert_eq!(engine.info().base.name, "main");
    assert_eq!(engine.info().base.short.len(), 7);
    view.drain(&rx, 100);
    assert!(view.agent.len() >= 3);
}

#[test]
fn the_main_row_leaves_out_a_nested_worktree() {
    let fix = Fix::new();
    let inner = fix.nested("inner");
    write_in(&inner, "deep.txt", "d\n");
    let (_engine, _rx, view) = boot(&fix, "main");
    let main = &view.sums[&view.rows[0].id];
    assert!(main.files.is_empty(), "{:?}", main.files);
    assert!(!main.dirty);
    let inner_sum = &view.sums[&view.id_of(&inner)];
    assert_eq!(inner_sum.files.len(), 1);
}

#[test]
fn a_work_tree_change_updates_one_row_only() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let two = fix.tree("two");
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 300);
    let (a, b) = (view.id_of(&one), view.id_of(&two));
    let before = view.counts.clone();
    std::thread::sleep(Duration::from_millis(500));
    write_in(&one, "new.txt", "x\ny\n");
    assert!(view.pump(&rx, 20, |v| v.sums[&a].files.len() == 1));
    view.drain(&rx, 500);
    assert_eq!(view.sums[&a].added, 2);
    assert!(view.sums[&a].dirty);
    assert!(view.activity.contains(&a));
    assert_eq!(view.counts[&b], before[&b]);
    assert_eq!(view.counts[&view.rows[0].id], before[&view.rows[0].id]);
}

#[test]
fn a_burst_of_writes_coalesces() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 300);
    let a = view.id_of(&one);
    let before = view.counts[&a];
    std::thread::sleep(Duration::from_millis(500));
    for n in 0..40 {
        write_in(&one, &format!("f{n}.txt"), "x\n");
    }
    assert!(view.pump(&rx, 20, |v| v.sums[&a].files.len() == 40));
    assert!(view.counts[&a] - before <= 6, "{} summaries", view.counts[&a] - before);
}

#[test]
fn rows_that_change_the_same_path_overlap() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let two = fix.tree("two");
    let three = fix.tree("three");
    commit_in(&one, "shared.txt", "one\n");
    commit_in(&two, "shared.txt", "two\n");
    commit_in(&three, "other.txt", "three\n");
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 200);
    let (a, b) = (view.id_of(&one), view.id_of(&two));
    assert_eq!(
        view.overlaps,
        vec![Overlap { a: a.min(b), b: a.max(b), paths: vec!["shared.txt".into()] }]
    );
}

#[test]
fn a_commit_on_the_base_moves_every_row() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let two = fix.tree("two");
    let (_engine, rx, mut view) = boot(&fix, "main");
    let old = view.base.clone();
    std::thread::sleep(Duration::from_millis(500));
    fix.commit("m.txt", "m\n");
    let (a, b) = (view.id_of(&one), view.id_of(&two));
    assert!(view.pump(&rx, 20, |v| v.sums[&a].behind == 1 && v.sums[&b].behind == 1));
    assert_ne!(view.base, old);
    assert_eq!(view.base.as_ref().unwrap().id, fix.git(&["rev-parse", "main"]));
}

#[test]
fn a_commit_in_a_row_updates_its_counts() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let (_engine, rx, mut view) = boot(&fix, "main");
    std::thread::sleep(Duration::from_millis(500));
    commit_in(&one, "a.txt", "1\n");
    let a = view.id_of(&one);
    assert!(view.pump(&rx, 20, |v| v.sums[&a].ahead == 1 && v.sums[&a].files.len() == 1));
    assert_eq!(view.sums[&a].head, fix.git(&["rev-parse", "one"]));
}

#[test]
fn the_agent_file_has_its_own_message() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 300);
    let a = view.id_of(&one);
    let meta = view.rows.iter().find(|r| r.id == a).unwrap().clone();
    view.agent.clear();
    std::thread::sleep(Duration::from_millis(500));
    let file = agent_file(&meta);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{\"t\":1,\"agent\":\"x\",\"by\":\"report\"}\n").unwrap();
    assert!(view.pump(&rx, 20, |v| v.agent.contains(&a)));
    assert!(!view.agent.contains(&view.rows[0].id));
}

#[test]
fn a_new_worktree_appears_and_a_removed_one_goes() {
    let fix = Fix::new();
    let (_engine, rx, mut view) = boot(&fix, "main");
    std::thread::sleep(Duration::from_millis(500));
    let extra = fix.tree("extra");
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 2 && v.sums.len() == 2));
    let id = view.id_of(&extra);
    git_in(&fix.main, &["worktree", "remove", "--force", extra.to_str().unwrap()]);
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 1));
    assert!(view.rows.iter().all(|r| r.id != id));
}

#[test]
fn an_idle_engine_sends_nothing() {
    let fix = Fix::new();
    let _one = fix.tree("one");
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 1500);
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err());
}

#[test]
fn a_dropped_engine_sends_nothing() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let (engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 300);
    drop(engine);
    while rx.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(300));
    write_in(&one, "late.txt", "x\n");
    assert!(rx.recv_timeout(Duration::from_secs(3)).is_err());
}

#[test]
fn start_refuses_a_missing_base_and_a_bare_repo() {
    let fix = Fix::new();
    let (tx, _rx) = channel();
    let err = Engine::start(tx.clone(), &fix.main, Some("nope")).err().unwrap();
    assert!(err.to_string().contains("nope"));
    let bare = fix.parent.join("bare.git");
    git_in(
        &fix.main,
        &["clone", "--quiet", "--bare", fix.main.to_str().unwrap(), bare.to_str().unwrap()],
    );
    let err = Engine::start(tx, &bare, Some("main")).err().unwrap();
    assert!(err.to_string().contains("git worktree add"), "{err}");
}

fn rows_from(path: &std::path::Path, want: usize) -> (RepoInfo, Vec<String>) {
    let (tx, rx) = channel();
    let engine = Engine::start(tx, path, None).expect("start");
    let mut view = View::default();
    assert!(view.pump(&rx, 20, |v| v.rows.len() >= want), "{:?}", view.rows);
    let mut names: Vec<String> = view.rows.iter().map(|r| r.name.clone()).collect();
    names.sort();
    (engine.info().clone(), names)
}

#[test]
fn a_bare_clone_with_worktrees_opens_from_any_of_them() {
    let fix = Fix::new();
    let bare = fix.parent.join("hub.git");
    git_in(&fix.parent, &["clone", "--quiet", "--bare", fix.main.to_str().unwrap(), "hub.git"]);
    let main_wt = fix.parent.join("hub-main");
    let feat = fix.parent.join("hub-feat");
    git_in(&bare, &["worktree", "add", "--quiet", main_wt.to_str().unwrap(), "main"]);
    git_in(&bare, &["worktree", "add", "--quiet", "-b", "feat", feat.to_str().unwrap(), "main"]);
    for start in [&main_wt, &feat, &bare] {
        let (info, names) = rows_from(start, 2);
        assert_eq!(info.base.name, "main");
        assert_eq!(info.root, crate::git::canonical(&bare).unwrap());
        assert_eq!(names, ["hub-feat", "hub-main"], "from {start:?}");
    }
}

#[test]
fn a_repo_marked_bare_by_mistake_still_opens() {
    let fix = Fix::new();
    let one = fix.tree("one");
    fix.git(&["config", "core.bare", "true"]);
    for start in [&fix.main, &one] {
        let (info, names) = rows_from(start, 1);
        assert_eq!(info.base.name, "main", "from {start:?}");
        assert_eq!(names, ["repo-one"], "git treats the main folder as bare");
    }
}

#[test]
fn start_picks_the_default_base() {
    let fix = Fix::new();
    let (tx, _rx) = channel();
    let engine = Engine::start(tx, &fix.main, None).unwrap();
    assert_eq!(engine.info().base.name, "main");
    assert_eq!(engine.info().root, crate::git::canonical(&fix.main).unwrap());
}

#[test]
fn start_works_from_inside_a_linked_worktree() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let (tx, rx) = channel();
    let engine = Engine::start(tx, &one, Some("main")).unwrap();
    assert_eq!(engine.info().root, crate::git::canonical(&fix.main).unwrap());
    let mut view = View::default();
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 2 && v.sums.len() == 2));
}

#[test]
fn adding_a_worktree_does_not_recompute_the_others() {
    let fix = Fix::new();
    let (_engine, rx, mut view) = boot(&fix, "main");
    view.drain(&rx, 300);
    let main = view.rows[0].id;
    let before = view.counts[&main];
    std::thread::sleep(Duration::from_millis(500));
    let _extra = fix.tree("extra");
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 2 && v.sums.len() == 2));
    view.drain(&rx, 800);
    assert_eq!(view.counts[&main], before);
}

fn with_remote_main_only() -> (Fix, std::path::PathBuf) {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let up = fix.parent.join("up.git");
    git_in(&fix.parent, &["clone", "--quiet", "--bare", fix.main.to_str().unwrap(), "up.git"]);
    fix.git(&["remote", "add", "origin", up.to_str().unwrap()]);
    fix.git(&["fetch", "--quiet", "origin"]);
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    fix.git(&["branch", "-D", "main"]);
    (fix, feat)
}

#[test]
fn with_no_local_main_the_base_is_the_remote_one() {
    let (fix, feat) = with_remote_main_only();
    for start in [&fix.main, &feat] {
        let (tx, _rx) = channel();
        let engine = Engine::start(tx, start, None).expect("start");
        assert_eq!(engine.info().base.name, "origin/main", "from {start:?}");
    }
}

#[test]
fn a_reftable_repo_says_so() {
    let parent = std::env::temp_dir().join(format!("lazier-reftable-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    std::fs::create_dir_all(&parent).unwrap();
    let made = std::process::Command::new("git")
        .args(["init", "--quiet", "--ref-format=reftable", "-b", "main"])
        .arg(parent.join("r"))
        .status();
    if made.is_ok_and(|s| s.success()) {
        let (tx, _rx) = channel();
        let err = Engine::start(tx.clone(), &parent.join("r"), None).err().unwrap();
        assert!(err.to_string().contains("reftable"), "{err}");
        let err = crate::git::spawn(tx, &parent.join("r")).err().unwrap();
        assert!(err.to_string().contains("reftable"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&parent);
}
