use super::tests::{Fix, commit_in, git_in, write_in};
use crate::git::read;

fn id(fix: &Fix, rev: &str) -> String {
    fix.git(&["rev-parse", rev])
}

#[test]
fn the_worktree_list_has_main_linked_and_nested() {
    let fix = Fix::new();
    let linked = fix.tree("feat");
    let nested = fix.nested("inner");
    let facts = read::worktree_facts(&fix.open());
    assert_eq!(facts.len(), 3);
    assert!(facts[0].main);
    assert_eq!(facts[0].path, crate::git::canonical(&fix.main).unwrap());
    assert_eq!(facts[0].branch.as_deref(), Some("main"));
    assert_eq!(facts[0].head.as_deref(), Some(id(&fix, "main").as_str()));
    let paths: Vec<_> = facts.iter().map(|f| f.path.clone()).collect();
    assert!(paths.contains(&linked));
    assert!(paths.contains(&nested));
    let feat = facts.iter().find(|f| f.path == linked).unwrap();
    assert!(!feat.main && !feat.prunable);
    assert_eq!(feat.branch.as_deref(), Some("feat"));
    assert!(feat.git_dir.ends_with("worktrees/repo-feat"), "{:?}", feat.git_dir);
}

#[test]
fn a_linked_handle_gives_the_same_list() {
    let fix = Fix::new();
    let linked = fix.tree("feat");
    let from_linked = gix::open(&linked).unwrap();
    assert_eq!(read::worktree_facts(&from_linked).len(), 2);
    assert!(read::worktree_facts(&from_linked)[0].main);
}

#[test]
fn a_removed_directory_is_prunable() {
    let fix = Fix::new();
    let linked = fix.tree("gone");
    std::fs::remove_dir_all(&linked).unwrap();
    let facts = read::worktree_facts(&fix.open());
    let gone = facts.iter().find(|f| !f.main).unwrap();
    assert!(gone.prunable);
    assert_eq!(gone.branch.as_deref(), Some("gone"));
    assert_eq!(gone.head.as_deref(), Some(id(&fix, "gone").as_str()));
}

#[test]
fn a_moved_away_folder_keeps_its_branch_and_head() {
    let fix = Fix::new();
    let linked = fix.tree("moved");
    let elsewhere = fix.parent.join("elsewhere");
    std::fs::rename(&linked, &elsewhere).unwrap();
    let facts = read::worktree_facts(&fix.open());
    let gone = facts.iter().find(|f| !f.main).unwrap();
    assert!(gone.prunable);
    assert_eq!(gone.branch.as_deref(), Some("moved"));
    assert_eq!(gone.head.as_deref(), Some(id(&fix, "moved").as_str()));
}

#[test]
fn a_gone_detached_worktree_keeps_its_head() {
    let fix = Fix::new();
    let linked = fix.tree("loose");
    git_in(&linked, &["checkout", "--quiet", "--detach"]);
    std::fs::remove_dir_all(&linked).unwrap();
    let facts = read::worktree_facts(&fix.open());
    let gone = facts.iter().find(|f| !f.main).unwrap();
    assert_eq!(gone.branch, None);
    assert_eq!(gone.head.as_deref(), Some(id(&fix, "main").as_str()));
}

#[test]
fn ahead_and_behind_count_against_the_base() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "a\n");
    commit_in(&tree, "b.txt", "b\n");
    fix.commit("m.txt", "m\n");
    let repo = fix.open();
    let (head, base) = (id(&fix, "feat"), id(&fix, "main"));
    assert_eq!(read::count_hidden(&repo, &head, &base), Some(2));
    assert_eq!(read::count_hidden(&repo, &base, &head), Some(1));
    assert_eq!(read::merge_base(&repo, &head, &base), Some(id(&fix, "main~1")));
}

#[test]
fn tree_changes_count_lines() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n2\n3\n");
    commit_in(&tree, "start.txt", "first\nmore\n");
    git_in(&tree, &["rm", "--quiet", "start.txt"]);
    git_in(&tree, &["commit", "--quiet", "-m", "drop"]);
    let repo = fix.open();
    let changes = read::tree_changes(&repo, &id(&fix, "main"), &id(&fix, "feat")).unwrap();
    let got: Vec<_> =
        changes.iter().map(|c| (c.path.as_str(), c.kind, c.added, c.removed)).collect();
    assert_eq!(got, vec![("a.txt", 'A', 3, 0), ("start.txt", 'D', 0, 1)]);
}

#[test]
fn the_conflict_check_sees_clean_conflict_and_behind() {
    let fix = Fix::new();
    let clash = fix.tree("clash");
    let calm = fix.tree("calm");
    commit_in(&clash, "start.txt", "mine\n");
    commit_in(&calm, "other.txt", "x\n");
    fix.commit("start.txt", "theirs\n");
    let repo = fix.open();
    let base = id(&fix, "main");
    let hit = read::merge_conflicts(&repo, &base, &id(&fix, "clash")).unwrap();
    assert_eq!(hit, vec!["start.txt"]);
    let ok = read::merge_conflicts(&repo, &base, &id(&fix, "calm")).unwrap();
    assert!(ok.is_empty());
    assert_eq!(read::count_hidden(&repo, &base, &id(&fix, "calm")), Some(1));
}

#[test]
fn the_conflict_text_holds_markers() {
    let fix = Fix::new();
    let clash = fix.tree("clash");
    commit_in(&clash, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    let repo = fix.open();
    let text = read::merge_text(&repo, &id(&fix, "main"), &id(&fix, "clash"), "start.txt").unwrap();
    assert!(text.contains("<<<<<<<") && text.contains("=======") && text.contains(">>>>>>>"));
    assert!(text.contains("mine") && text.contains("theirs"));
    assert!(fix.git(&["count-objects", "-v"]).contains("count: "));
}

#[test]
fn the_merge_check_writes_no_loose_object() {
    let fix = Fix::new();
    let clash = fix.tree("clash");
    commit_in(&clash, "start.txt", "mine\n");
    fix.commit("start.txt", "theirs\n");
    let before = fix.git(&["count-objects"]);
    let repo = fix.open();
    read::merge_conflicts(&repo, &id(&fix, "main"), &id(&fix, "clash")).unwrap();
    assert_eq!(fix.git(&["count-objects"]), before);
}

#[test]
fn commits_between_lists_the_branch_commits() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "a\n");
    commit_in(&tree, "b.txt", "b\n");
    let list = read::commits_between(&fix.open(), &id(&fix, "feat"), &id(&fix, "main"));
    let subjects: Vec<_> = list.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, vec!["edit b.txt", "edit a.txt"]);
    assert_eq!(list[0].id.len(), 7);
    assert!(list[0].time > 1_000_000_000);
}

#[test]
fn the_default_base_follows_origin_then_main_then_master() {
    let fix = Fix::new();
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("main"));
    fix.git(&["branch", "dev"]);
    fix.git(&["update-ref", "refs/remotes/origin/dev", "dev"]);
    fix.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/dev"]);
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("dev"));
    fix.git(&["branch", "-D", "dev"]);
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("main"));
    fix.git(&["branch", "-m", "main", "master"]);
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("master"));
    fix.git(&["checkout", "--quiet", "-b", "work"]);
    fix.git(&["branch", "-D", "master"]);
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("origin/dev"));
    fix.git(&["update-ref", "-d", "refs/remotes/origin/HEAD"]);
    fix.git(&["update-ref", "-d", "refs/remotes/origin/dev"]);
    assert_eq!(read::default_base(&fix.open()).as_deref(), Some("work"));
}

#[test]
fn a_ref_name_gives_an_id() {
    let fix = Fix::new();
    let repo = fix.open();
    assert_eq!(read::ref_id(&repo, "main"), Some(id(&fix, "main")));
    assert_eq!(read::ref_id(&repo, "nope"), None);
    write_in(&fix.main, "x", "x");
}
