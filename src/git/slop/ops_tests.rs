#[path = "fix_tests.rs"]
mod fix_tests;

use super::tests::{Fix, commit_in, git_in, write_in};
use super::types::*;
use super::view_tests::boot;

fn land(fix: &Fix, name: &str) -> (Done, super::view_tests::View) {
    let tree = fix.parent.join(format!("repo-{name}"));
    let (engine, rx, mut view) = boot(fix, "main");
    let id = view.id_of(&crate::git::canonical(&tree).unwrap());
    let done = view.ask(&engine, &rx, Request::Land { id, busy: false });
    (done, view)
}

#[test]
fn land_rebases_then_moves_the_base_in_the_worktree_that_holds_it() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    let (done, _view) = land(&fix, "feat");
    assert!(done.ok, "{done:?}");
    assert_eq!(done.output[0], "landed feat into main");
    assert_eq!(fix.git(&["rev-parse", "main"]), git_in(&feat, &["rev-parse", "feat"]));
    assert_eq!(fix.git(&["log", "--format=%s", "main"]), "edit a.txt\nedit m.txt\nedit start.txt");
    assert!(fix.main.join("a.txt").exists());
}

#[test]
fn land_moves_the_base_with_update_ref_when_no_worktree_holds_it() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    let (done, _view) = land(&fix, "feat");
    assert!(done.ok, "{done:?}");
    assert_eq!(fix.git(&["rev-parse", "main"]), git_in(&feat, &["rev-parse", "feat"]));
    assert_eq!(fix.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "work");
}

#[test]
fn land_updates_the_rows_and_the_base_after_it_ends() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let other = fix.tree("other");
    commit_in(&feat, "a.txt", "a\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let (a, b) = (view.id_of(&feat), view.id_of(&other));
    let done = view.ask(&engine, &rx, Request::Land { id: a, busy: false });
    assert!(done.ok, "{done:?}");
    assert!(view.pump(&rx, 20, |v| v.sums[&b].behind == 1 && v.sums[&a].ahead == 0));
    assert_eq!(view.base.as_ref().unwrap().id, fix.git(&["rev-parse", "main"]));
}

#[test]
fn land_refuses_a_busy_agent_and_a_dirty_worktree() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let busy = view.ask(&engine, &rx, Request::Land { id, busy: true });
    assert!(busy.refused && busy.output[0].contains("works or waits"), "{busy:?}");
    write_in(&feat, "wip.txt", "x\n");
    let dirty = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(dirty.refused && dirty.output[0].contains("uncommitted"), "{dirty:?}");
    assert_ne!(fix.git(&["rev-parse", "main"]), git_in(&feat, &["rev-parse", "feat"]));
}

#[test]
fn remove_names_the_dirty_files_and_the_unmerged_commits_together() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    write_in(&feat, "wip.txt", "x\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let no = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: false });
    assert!(no.refused && no.can_force, "{no:?}");
    assert_eq!(no.output, ["uncommitted changes", "1 commit not on main"]);
}

#[test]
fn land_refuses_a_clash_with_the_base() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    let (done, _view) = land(&fix, "feat");
    assert!(done.refused && done.output[0].contains("clashes"), "{done:?}");
}

#[test]
fn land_refuses_when_the_base_worktree_is_dirty() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.write("start.txt", "dirty\n");
    let (done, _view) = land(&fix, "feat");
    assert!(done.refused && done.output[0].contains("holds the base"), "{done:?}");
}

#[test]
fn a_nested_worktree_does_not_make_the_base_worktree_dirty() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let _inner = fix.nested("inner");
    commit_in(&feat, "a.txt", "a\n");
    let (done, _view) = land(&fix, "feat");
    assert!(done.ok, "{done:?}");
}

#[test]
fn a_failed_rebase_is_aborted() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "mine\n");
    commit_in(&feat, "start.txt", "first\n");
    fix.commit("start.txt", "theirs\n");
    let head = git_in(&feat, &["rev-parse", "HEAD"]);
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(!done.ok && !done.refused, "{done:?}");
    assert!(done.output.iter().any(|l| l.contains("aborted")), "{done:?}");
    assert_eq!(git_in(&feat, &["rev-parse", "HEAD"]), head);
    let dir = git_in(&feat, &["rev-parse", "--git-dir"]);
    assert!(!feat.join(&dir).join("rebase-merge").exists());
    assert!(git_in(&feat, &["status", "--porcelain"]).is_empty());
}

#[test]
fn rebase_moves_a_clean_row_onto_the_base() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(done.ok, "{done:?}");
    assert_eq!(git_in(&feat, &["rev-list", "--count", "main..feat"]), "1");
    assert_eq!(git_in(&feat, &["rev-list", "--count", "feat..main"]), "0");
    assert!(view.pump(&rx, 20, |v| v.sums[&id].behind == 0));
}

#[test]
fn rebase_refuses_a_row_that_is_not_behind_or_is_busy() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let same = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(same.refused && same.output[0].contains("up to date"), "{same:?}");
    fix.commit("m.txt", "m\n");
    assert!(view.pump(&rx, 20, |v| v.sums[&id].behind == 1));
    let busy = view.ask(&engine, &rx, Request::Rebase { id, busy: true });
    assert!(busy.refused && busy.output[0].contains("works or waits"), "{busy:?}");
}

#[test]
fn rebase_all_takes_the_rows_that_can_move() {
    let fix = Fix::new();
    let one = fix.tree("one");
    let two = fix.tree("two");
    let three = fix.tree("three");
    let four = fix.tree("four");
    for tree in [&one, &two, &three] {
        commit_in(tree, &format!("{}.txt", tree.file_name().unwrap().to_string_lossy()), "x\n");
    }
    write_in(&three, "wip.txt", "x\n");
    fix.commit("m.txt", "m\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let busy = view.id_of(&two);
    let done = view.ask(&engine, &rx, Request::RebaseAll { busy: vec![busy] });
    assert_eq!(done.op, Op::RebaseAll);
    assert!(done.ok, "{done:?}");
    assert_eq!(done.output[0], "2 rebased, 0 failed, 2 skipped");
    assert_eq!(git_in(&one, &["rev-list", "--count", "one..main"]), "0");
    assert_eq!(git_in(&two, &["rev-list", "--count", "two..main"]), "1");
    assert_eq!(git_in(&three, &["rev-list", "--count", "three..main"]), "1");
    assert_eq!(git_in(&four, &["rev-list", "--count", "four..main"]), "0");
}

#[test]
fn remove_refuses_dirty_and_unmerged_until_forced() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    write_in(&feat, "wip.txt", "x\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let first = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: false });
    assert!(first.refused && first.can_force, "{first:?}");
    assert!(feat.exists());
    let forced = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: true });
    assert!(forced.ok, "{forced:?}");
    assert!(!feat.exists());
    assert!(!fix.git(&["branch", "--list", "feat"]).contains("feat"));
}

#[test]
fn remove_takes_a_merged_clean_worktree_and_its_branch() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: false });
    assert!(done.ok, "{done:?}");
    assert!(!feat.exists());
    assert!(fix.git(&["branch", "--list", "feat"]).is_empty());
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 1));
}

#[test]
fn remove_never_takes_the_main_worktree_or_a_busy_row() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let (engine, rx, mut view) = boot(&fix, "main");
    let main = view.rows[0].id;
    let done = view.ask(&engine, &rx, Request::Remove { id: main, busy: false, force: true });
    assert!(done.refused && !done.can_force, "{done:?}");
    let id = view.id_of(&feat);
    let busy = view.ask(&engine, &rx, Request::Remove { id, busy: true, force: true });
    assert!(busy.refused && !busy.can_force, "{busy:?}");
    assert!(feat.exists() && fix.main.exists());
}

#[test]
fn a_new_worktree_goes_next_to_the_main_one() {
    let fix = Fix::new();
    let (engine, rx, mut view) = boot(&fix, "main");
    let done = view.ask(&engine, &rx, Request::NewWorktree { name: "fresh".into() });
    assert!(done.ok, "{done:?}");
    let path = fix.parent.join("repo-fresh");
    assert!(path.join("start.txt").exists());
    assert_eq!(git_in(&path, &["rev-parse", "--abbrev-ref", "HEAD"]), "fresh");
    assert!(view.pump(&rx, 20, |v| v.rows.len() == 2 && v.sums.len() == 2));
}

#[test]
fn a_new_worktree_refuses_a_bad_name_or_a_used_path() {
    let fix = Fix::new();
    let (engine, rx, mut view) = boot(&fix, "main");
    let bad = view.ask(&engine, &rx, Request::NewWorktree { name: "a b".into() });
    assert!(bad.refused, "{bad:?}");
    std::fs::create_dir_all(fix.parent.join("repo-taken")).unwrap();
    let taken = view.ask(&engine, &rx, Request::NewWorktree { name: "taken".into() });
    assert!(taken.refused && taken.output[0].contains("exists"), "{taken:?}");
}

#[test]
fn landing_twice_is_refused_at_once() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let first = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(first.ok);
    let again = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(again.refused && again.output[0].contains("no commits"), "{again:?}");
}

#[test]
fn land_onto_a_remote_base_is_refused_with_the_way_out() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    let up = fix.parent.join("up.git");
    git_in(&fix.parent, &["clone", "--quiet", "--bare", fix.main.to_str().unwrap(), "up.git"]);
    fix.git(&["remote", "add", "origin", up.to_str().unwrap()]);
    fix.git(&["fetch", "--quiet", "origin"]);
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    fix.git(&["branch", "-D", "main"]);
    let (engine, rx, mut view) = boot(&fix, "origin/main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(done.refused, "{done:?}");
    assert!(done.output[0].contains("git branch main origin/main"), "{done:?}");
}
