use super::detail::base_commits_touching;
use super::exec::read_capped;
use super::tests::{Fix, commit_in, git_in, write_in};
use super::types::*;
use super::view_tests::boot;

#[test]
fn the_diff_text_of_a_file_is_against_the_merge_base() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "first\nsecond\n");
    write_in(&feat, "start.txt", "first\nsecond\nthird\n");
    fix.commit("other.txt", "later\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    engine.send(Request::Diff { id, path: "start.txt".into(), seq: 7, split: false });
    assert!(view.pump(&rx, 20, |v| !v.diffs.is_empty()));
    let d = &view.diffs[0];
    assert_eq!((d.id, d.seq, d.path.as_str()), (id, 7, "start.txt"));
    assert!(d.vs_base.contains("+second") && d.vs_base.contains("+third"), "{}", d.vs_base);
    assert!(!d.vs_base.contains("later"));
    assert!(d.committed.is_empty() && d.work.is_empty());
}

#[test]
fn the_split_diff_has_the_committed_part_then_the_work_tree_part() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "first\nsecond\n");
    write_in(&feat, "start.txt", "first\nsecond\nthird\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    engine.send(Request::Diff { id, path: "start.txt".into(), seq: 1, split: true });
    assert!(view.pump(&rx, 20, |v| !v.diffs.is_empty()));
    let d = &view.diffs[0];
    assert!(d.committed.contains("+second") && !d.committed.contains("+third"));
    assert!(d.work.contains("+third") && !d.work.contains("+second"));
    assert!(d.vs_base.contains("+second") && d.vs_base.contains("+third"));
}

#[test]
fn an_untracked_file_has_a_diff_too() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    write_in(&feat, "new.txt", "hello\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    engine.send(Request::Diff { id, path: "new.txt".into(), seq: 1, split: true });
    assert!(view.pump(&rx, 20, |v| !v.diffs.is_empty()));
    let d = &view.diffs[0];
    assert!(d.vs_base.contains("+hello") && d.work.contains("+hello") && d.committed.is_empty());
}

#[test]
fn a_huge_diff_is_cut() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    write_in(&feat, "big.txt", &"line of text\n".repeat(200_000));
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    engine.send(Request::Diff { id, path: "big.txt".into(), seq: 1, split: false });
    assert!(view.pump(&rx, 30, |v| !v.diffs.is_empty()));
    let text = &view.diffs[0].vs_base;
    assert!(text.len() < 1_100_000 && text.ends_with("the rest is cut\n"));
}

#[test]
fn a_diff_of_a_very_large_file_is_read_up_to_the_limit_only() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    write_in(&feat, "big.txt", &"line of text\n".repeat(3_000_000));
    let args = ["diff", "--no-index", "--", "/dev/null", "big.txt"];
    let (bytes, cut) = read_capped(&feat, &args, 1 << 20).unwrap();
    assert!(cut && bytes.len() == 1 << 20);
    let (small, cut) = read_capped(&feat, &args, 1 << 30).unwrap();
    assert!(!cut && small.len() > 39_000_000);
}

#[test]
fn the_commits_not_on_the_base_are_listed_newest_first() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "a.txt", "a\n");
    commit_in(&feat, "b.txt", "b\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    engine.send(Request::Commits(view.id_of(&feat)));
    assert!(view.pump(&rx, 20, |v| !v.commits.is_empty()));
    let subjects: Vec<_> = view.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, vec!["edit b.txt", "edit a.txt"]);
}

#[test]
fn the_conflict_text_comes_from_the_merge_result() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    let id = view.id_of(&feat);
    assert_eq!(view.sums[&id].merge, Merge::Conflict(vec!["start.txt".into()]));
    engine.send(Request::Conflict { id, path: "start.txt".into(), seq: 3 });
    assert!(view.pump(&rx, 20, |v| !v.conflicts.is_empty()));
    let text = view.conflicts[0].clone().unwrap();
    assert!(text.contains("<<<<<<<") && text.contains(">>>>>>>") && text.contains("mine"));
    assert_eq!(git_in(&feat, &["status", "--porcelain"]), "");
}

#[test]
fn the_brief_names_the_conflicts_and_the_base_commits_that_touched_them() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    commit_in(&feat, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    fix.commit("unrelated.txt", "u\n");
    let (engine, rx, mut view) = boot(&fix, "main");
    engine.send(Request::Brief(view.id_of(&feat)));
    assert!(view.pump(&rx, 20, |v| !v.briefs.is_empty()));
    let b = &view.briefs[0];
    assert_eq!(b.branch, "feat");
    assert_eq!(b.base.name, "main");
    assert_eq!(b.base.short.len(), 7);
    assert_eq!(b.conflicts, vec!["start.txt"]);
    let subjects: Vec<_> = b.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, vec!["edit start.txt"]);
    assert!(b.commits[0].id.len() >= 7);
}

#[test]
fn base_commits_only_count_after_the_merge_base_and_for_the_paths() {
    let fix = Fix::new();
    let mb = fix.git(&["rev-parse", "HEAD"]);
    fix.commit("a.txt", "a\n");
    fix.commit("b.txt", "b\n");
    fix.commit("a.txt", "a2\n");
    let tip = fix.git(&["rev-parse", "HEAD"]);
    let got = base_commits_touching(&fix.main, &mb, &tip, &["a.txt".into()]);
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|c| c.subject == "edit a.txt"));
    assert!(base_commits_touching(&fix.main, &mb, &tip, &[]).is_empty());
    let all = base_commits_touching(&fix.main, &mb, &tip, &["a.txt".into(), "b.txt".into()]);
    assert_eq!(all.len(), 3);
}

#[test]
fn a_gone_row_gets_no_reply() {
    let fix = Fix::new();
    let (engine, rx, mut view) = boot(&fix, "main");
    engine.send(Request::Diff { id: 99, path: "x".into(), seq: 1, split: false });
    engine.send(Request::Brief(99));
    view.drain(&rx, 500);
    assert!(view.diffs.is_empty() && view.briefs.is_empty());
}
