use std::path::Path;

use super::rows::{Base, Cache, Hint, Job, compute};
use super::rules::nested_roots;
use super::tests::{Fix, commit_in, git_in, write_in};
use super::types::{Merge, RowMeta, Summary};

fn meta(path: &Path) -> RowMeta {
    RowMeta {
        id: 1,
        path: path.to_path_buf(),
        git_dir: path.join(".git"),
        name: "x".into(),
        main: false,
        branch: None,
        head: String::new(),
        locked: false,
        prunable: false,
    }
}

fn summary(fix: &Fix, path: &Path, hint: Hint, cache: &mut Cache, all: &[&Path]) -> Summary {
    let base = Base { name: "main".into(), id: fix.git(&["rev-parse", "main"]) };
    let repo = fix.open();
    let roots: Vec<_> = all.iter().map(|p| p.to_path_buf()).collect();
    let nested = nested_roots(path, &roots);
    compute(Job { repo: &repo, meta: &meta(path), base: &base, nested: &nested, hint }, cache)
}

fn file<'a>(s: &'a Summary, path: &str) -> &'a super::types::FileChange {
    s.files.iter().find(|f| f.path == path).unwrap_or_else(|| panic!("no {path}: {:?}", s.files))
}

#[test]
fn changes_hold_committed_staged_work_tree_and_untracked() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n2\n3\n");
    write_in(&tree, "start.txt", "first\nsecond\n");
    git_in(&tree, &["add", "start.txt"]);
    write_in(&tree, "a.txt", "1\n2\n3\n4\n");
    write_in(&tree, "new.txt", "x\ny\n");
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    let a = file(&s, "a.txt");
    assert_eq!(
        (a.status, a.committed, a.staged, a.work, a.added, a.removed),
        ('A', true, false, true, 4, 0)
    );
    let st = file(&s, "start.txt");
    assert_eq!(
        (st.status, st.committed, st.staged, st.work, st.added),
        ('M', false, true, false, 1)
    );
    let n = file(&s, "new.txt");
    assert_eq!((n.status, n.committed, n.staged, n.work, n.added), ('A', false, false, true, 2));
    assert_eq!((s.added, s.removed, s.files.len()), (7, 0, 3));
    assert!(s.dirty);
    assert!(s.last_change > 1_000_000_000);
    assert_eq!(s.branch.as_deref(), Some("feat"));
    assert_eq!(s.ahead, 1);
    assert_eq!(s.behind, 0);
}

#[test]
fn a_clean_branch_with_commits_lists_only_committed_files() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n");
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert!(!s.dirty);
    assert_eq!(s.last_change, 0);
    assert_eq!(s.files.len(), 1);
    assert!(file(&s, "a.txt").committed);
    assert_eq!(s.merge, Merge::Clean);
}

#[test]
fn a_file_put_back_to_the_base_text_is_not_a_change() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    write_in(&tree, "start.txt", "edited\n");
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert_eq!(s.files.len(), 1);
    write_in(&tree, "start.txt", "first\n");
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert!(s.files.is_empty());
}

#[test]
fn a_committed_then_deleted_file_is_no_change() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n");
    std::fs::remove_file(tree.join("a.txt")).unwrap();
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert!(s.files.is_empty());
    std::fs::remove_file(tree.join("start.txt")).unwrap();
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert_eq!((file(&s, "start.txt").status, s.removed), ('D', 1));
}

#[test]
fn the_merge_flag_follows_the_base() {
    let fix = Fix::new();
    let clash = fix.tree("clash");
    let calm = fix.tree("calm");
    let same = fix.tree("same");
    commit_in(&clash, "start.txt", "mine\n");
    commit_in(&calm, "other.txt", "x\n");
    fix.commit("start.txt", "theirs\n");
    let mut cache = Cache::default();
    let s = summary(&fix, &clash, Hint::Full, &mut cache, &[]);
    assert_eq!(s.merge, Merge::Conflict(vec!["start.txt".into()]));
    let s = summary(&fix, &calm, Hint::Full, &mut Cache::default(), &[]);
    assert_eq!((s.merge, s.ahead, s.behind), (Merge::Clean, 1, 1));
    let s = summary(&fix, &same, Hint::Full, &mut Cache::default(), &[]);
    assert_eq!((s.merge, s.ahead, s.behind), (Merge::Nothing, 0, 1));
}

#[test]
fn the_committed_part_is_reused_until_head_or_base_moves() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n");
    let mut cache = Cache::default();
    summary(&fix, &tree, Hint::Full, &mut cache, &[]);
    let first = cache.committed.as_ref().unwrap().head.clone();
    write_in(&tree, "b.txt", "b\n");
    summary(&fix, &tree, Hint::Paths(vec!["b.txt".into()]), &mut cache, &[]);
    assert_eq!(cache.committed.as_ref().unwrap().head, first);
    commit_in(&tree, "c.txt", "c\n");
    summary(&fix, &tree, Hint::Full, &mut cache, &[]);
    assert_ne!(cache.committed.as_ref().unwrap().head, first);
}

#[test]
fn a_path_hint_updates_only_those_paths() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    write_in(&tree, "one.txt", "1\n");
    let mut cache = Cache::default();
    let s = summary(&fix, &tree, Hint::Full, &mut cache, &[]);
    assert_eq!(s.files.len(), 1);
    write_in(&tree, "two.txt", "2\n");
    let s = summary(&fix, &tree, Hint::Paths(vec!["two.txt".into()]), &mut cache, &[]);
    assert_eq!(
        s.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        vec!["one.txt", "two.txt"]
    );
    std::fs::remove_file(tree.join("one.txt")).unwrap();
    let s = summary(&fix, &tree, Hint::Paths(vec!["one.txt".into()]), &mut cache, &[]);
    assert_eq!(s.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["two.txt"]);
}

#[test]
fn the_main_row_does_not_count_a_nested_worktree() {
    let fix = Fix::new();
    let nested = fix.nested("inner");
    write_in(&nested, "deep.txt", "d\n");
    write_in(&fix.main, "own.txt", "o\n");
    let main = crate::git::canonical(&fix.main).unwrap();
    let s = summary(&fix, &main, Hint::Full, &mut Cache::default(), &[&main, &nested]);
    let names: Vec<_> = s.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, vec!["own.txt"]);
    let s = summary(&fix, &main, Hint::Full, &mut Cache::default(), &[&main]);
    assert!(s.files.iter().any(|f| f.path.starts_with(".claude")), "{:?}", s.files);
}

#[test]
fn a_summary_of_one_row_is_quick() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    commit_in(&tree, "a.txt", "1\n");
    write_in(&tree, "b.txt", "2\n");
    let mut cache = Cache::default();
    summary(&fix, &tree, Hint::Full, &mut cache, &[]);
    let start = std::time::Instant::now();
    summary(&fix, &tree, Hint::Full, &mut cache, &[]);
    assert!(start.elapsed() < std::time::Duration::from_secs(3), "{:?}", start.elapsed());
}

#[cfg(unix)]
#[test]
fn a_fifo_in_the_work_tree_does_not_block_the_count() {
    let fix = Fix::new();
    let tree = fix.tree("feat");
    let made = std::process::Command::new("mkfifo").arg(tree.join("pipe")).status().unwrap();
    assert!(made.success());
    write_in(&tree, "plain.txt", "a\nb\n");
    let start = std::time::Instant::now();
    assert_eq!(super::rows::line_count(&tree.join("pipe")), 0);
    assert_eq!(super::rows::line_count(&tree.join("plain.txt")), 2);
    let s = summary(&fix, &tree, Hint::Full, &mut Cache::default(), &[]);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert!(s.files.iter().any(|f| f.path == "plain.txt"));
}
