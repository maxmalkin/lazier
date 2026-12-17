use std::time::{Duration, Instant};

use crate::git::slop::tests::{Fix, commit_in, git_in};
use crate::git::slop::types::*;
use crate::git::slop::view_tests::boot;

#[cfg(unix)]
pub fn hook(fix: &Fix, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let dir = fix.main.join(".git").join("hooks");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_background_child_of_a_hook_does_not_hold_the_land() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    hook(&fix, "post-rewrite", "sleep 9 &");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let start = Instant::now();
    let done = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(done.ok, "{done:?}");
    assert!(start.elapsed() < Duration::from_secs(6), "{:?}", start.elapsed());
    let again = Instant::now();
    let next = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(next.refused && again.elapsed() < Duration::from_secs(3), "{next:?}");
}

#[cfg(unix)]
#[test]
fn a_progress_line_keeps_only_its_last_piece() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    hook(&fix, "post-rewrite", "printf 'step one\\rstep two\\r\\n' >&2");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(done.ok, "{done:?}");
    assert!(done.output.iter().all(|l| !l.contains('\r')), "{:?}", done.output);
    assert!(done.output.iter().any(|l| l == "step two"), "{:?}", done.output);
    let _ = git_in(&feat, &["status", "--short"]);
}

#[cfg(unix)]
#[test]
fn land_stops_when_the_base_moves_after_the_rebase() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    let common = fix.main.join(".git");
    let script = format!(
        "G=\"git --git-dir={}\"\nT=$($G rev-parse main^{{tree}})\nC=$($G commit-tree $T -p main -m RACE)\n$G update-ref refs/heads/main $C\n",
        common.display()
    );
    hook(&fix, "post-rewrite", &script);
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(!done.ok && !done.refused, "{done:?}");
    assert!(done.output.iter().any(|l| l == "the base moved, try again"), "{done:?}");
    let log = fix.git(&["log", "--format=%s", "main"]);
    assert_eq!(log, "RACE\nedit m.txt\nedit start.txt");
}

#[cfg(unix)]
#[test]
fn a_rebase_that_never_started_is_not_aborted() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    hook(&fix, "pre-rebase", "echo nope >&2; exit 1");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(!done.ok && !done.refused, "{done:?}");
    assert!(done.output.iter().all(|l| !l.contains("abort")), "{done:?}");
}

#[test]
fn a_rebase_of_someone_else_is_left_alone() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    let (engine, _rx, _view) = boot(&fix, "main");
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&feat)
        .args(["rebase", "main"])
        .output()
        .unwrap();
    assert!(!status.status.success());
    let git_dir = git_in(&feat, &["rev-parse", "--absolute-git-dir"]);
    let theirs = std::path::Path::new(&git_dir).join("rebase-merge");
    assert!(theirs.exists());
    let tip = git_in(&feat, &["rev-parse", "HEAD"]);
    let ran = engine.shared().rebase_in(&feat, &tip);
    assert!(!ran.ok && ran.lines[0].contains("already"), "{:?}", ran.lines);
    assert!(theirs.exists());
    assert!(!ran.lines.iter().any(|l| l.contains("aborted")), "{:?}", ran.lines);
}

#[test]
fn the_base_worktree_must_still_be_on_the_base() {
    let fix = Fix::new();
    let (engine, _rx, _view) = boot(&fix, "main");
    assert!(engine.shared().base_holds(&fix.main));
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    assert!(!engine.shared().base_holds(&fix.main));
}

#[test]
fn a_row_that_just_committed_is_not_rebased_yet() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.commit("m.txt", "m\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    commit_in(&feat, "b.txt", "b\n");
    let done = view.ask(&engine, &rx, Request::Rebase { id, busy: false });
    assert!(done.refused && done.output[0].contains("a file changed"), "{done:?}");
}

#[test]
fn remove_deletes_a_merged_branch_even_when_the_main_head_is_elsewhere() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let landed = view.ask(&engine, &rx, Request::Land { id, busy: false });
    assert!(landed.ok, "{landed:?}");
    let done = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: false });
    assert!(done.ok && !feat.exists(), "{done:?}");
    assert!(fix.git(&["branch", "--list", "feat"]).is_empty());
}

#[test]
fn remove_says_when_the_branch_is_kept() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    std::fs::write(fix.main.join(".git/refs/heads/feat.lock"), "").unwrap();
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    let done = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: false });
    assert!(done.ok && !feat.exists(), "{done:?}");
    assert!(done.output.iter().any(|l| l == "worktree removed, branch kept"), "{done:?}");
    assert!(!fix.git(&["branch", "--list", "feat"]).is_empty());
}

#[test]
fn a_missing_folder_and_a_locked_worktree_get_a_clear_answer() {
    let fix = Fix::new();
    let gone = fix.tree("gone");
    let locked = fix.tree("locked");
    fix.git(&["worktree", "lock", locked.to_str().unwrap()]);
    std::fs::remove_dir_all(&gone).unwrap();
    let (engine, rx, mut view) = boot(&fix, "main");
    let gone_id = view.rows.iter().find(|r| r.prunable).unwrap().id;
    let done = view.ask(&engine, &rx, Request::Remove { id: gone_id, busy: false, force: true });
    assert!(done.refused && done.output[0].contains("git worktree prune"), "{done:?}");
    let id = view.id_of(&locked);
    let done = view.ask(&engine, &rx, Request::Remove { id, busy: false, force: true });
    assert!(done.refused && done.output[0].contains("unlock it first"), "{done:?}");
    assert!(locked.exists());
}
