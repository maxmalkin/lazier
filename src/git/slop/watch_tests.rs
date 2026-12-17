use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::rules::inner_root;
use super::tests::{Fix, commit_in, write_in};
use crate::git::watch::{GitEvent, GitKey, TreeEvent, classify, gather, spawn_common, spawn_row};

fn key(common: &str, rel: &str) -> Option<GitKey> {
    classify(Path::new(common), &Path::new(common).join(rel))
}

#[test]
fn git_dir_paths_map_to_keys() {
    let row = |n: &str| Some(GitKey::Row(n.into()));
    assert_eq!(key("/g", "HEAD"), row(""));
    assert_eq!(key("/g", "index"), row(""));
    assert_eq!(key("/g", "MERGE_HEAD"), row(""));
    assert_eq!(key("/g", "rebase-merge/msgnum"), row(""));
    assert_eq!(key("/g", "worktrees/a/HEAD"), row("a"));
    assert_eq!(key("/g", "worktrees/a/index"), row("a"));
    assert_eq!(key("/g", "worktrees/a/rebase-apply"), row("a"));
    assert_eq!(key("/g", "lazier/agent.jsonl"), Some(GitKey::Agent("".into())));
    assert_eq!(key("/g", "lazier/agent.jsonl.1"), Some(GitKey::Agent("".into())));
    assert_eq!(key("/g", "lazier"), Some(GitKey::Agent("".into())));
    assert_eq!(key("/g", "worktrees/a/lazier"), Some(GitKey::Agent("a".into())));
    assert_eq!(key("/g", "worktrees/a/lazier/agent.jsonl"), Some(GitKey::Agent("a".into())));
    assert_eq!(key("/g", "refs/heads/feat/x"), Some(GitKey::Branch("feat/x".into())));
    assert_eq!(key("/g", "refs/tags/v1"), Some(GitKey::Refs));
    assert_eq!(key("/g", "refs/remotes/origin/main"), Some(GitKey::Refs));
    assert_eq!(key("/g", "packed-refs"), Some(GitKey::Refs));
    assert_eq!(key("/g", "worktrees"), Some(GitKey::Relist));
    assert_eq!(key("/g", "worktrees/a"), Some(GitKey::Relist));
    assert_eq!(key("/g", "worktrees/a/gitdir"), Some(GitKey::Relist));
}

#[test]
fn noise_in_the_git_dir_maps_to_nothing() {
    for rel in [
        "objects/ab/cdef",
        "logs/HEAD",
        "index.lock",
        "refs/heads/main.lock",
        "FETCH_HEAD",
        "ORIG_HEAD",
        "worktrees/a/logs/HEAD",
        "worktrees/a/refs/heads/x",
        "worktrees/a/HEAD.lock",
        "hooks/pre-commit",
        "lazier/other.txt",
        "config",
    ] {
        assert_eq!(key("/g", rel), None, "{rel}");
    }
    assert_eq!(classify(Path::new("/g"), Path::new("/elsewhere/HEAD")), None);
}

#[test]
fn a_steady_stream_still_ends_at_the_max_wait() {
    let (tx, rx) = channel::<u32>();
    let sender = std::thread::spawn(move || {
        for n in 0..40 {
            if tx.send(n).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let start = Instant::now();
    let mut got = 0;
    gather(&rx, Duration::from_millis(200), Duration::from_millis(600), |_| got += 1);
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(500) && took < Duration::from_millis(900), "{took:?}");
    assert!(got > 5);
    drop(rx);
    let _ = sender.join();
}

#[test]
fn a_quiet_stream_ends_at_the_quiet_time() {
    let (tx, rx) = channel::<u32>();
    tx.send(1).unwrap();
    let start = Instant::now();
    gather(&rx, Duration::from_millis(100), Duration::from_secs(5), |_| ());
    assert!(start.elapsed() < Duration::from_millis(600));
}

fn next_keys(rx: &Receiver<GitEvent>, secs: u64, want: impl Fn(&HashSet<GitKey>) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if let Ok(GitEvent::Keys(keys)) = rx.recv_timeout(left)
            && want(&keys)
        {
            return true;
        }
    }
    false
}

#[test]
fn the_common_watcher_names_the_row_that_changed() {
    let fix = Fix::new();
    let feat = fix.tree("feat");
    let common = crate::git::canonical(&fix.main.join(".git")).unwrap();
    let (tx, rx) = channel();
    spawn_common(common.clone(), move |ev| tx.send(ev).is_ok());
    std::thread::sleep(Duration::from_millis(600));
    commit_in(&feat, "a.txt", "a\n");
    let name = "repo-feat".to_string();
    assert!(next_keys(&rx, 15, |k| k.contains(&GitKey::Row(name.clone()))), "no row key");
    commit_in(&fix.main, "m.txt", "m\n");
    assert!(next_keys(&rx, 15, |k| k.contains(&GitKey::Row("".into()))));
    let file = common.join("worktrees").join(&name).join("lazier").join("agent.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{}\n").unwrap();
    assert!(next_keys(&rx, 15, |k| k.contains(&GitKey::Agent(name.clone()))));
}

#[test]
fn the_common_watcher_sees_a_branch_move_and_a_new_worktree() {
    let fix = Fix::new();
    let common = crate::git::canonical(&fix.main.join(".git")).unwrap();
    let (tx, rx) = channel();
    spawn_common(common, move |ev| tx.send(ev).is_ok());
    std::thread::sleep(Duration::from_millis(600));
    fix.commit("m.txt", "m\n");
    assert!(next_keys(&rx, 15, |k| k.contains(&GitKey::Branch("main".into()))));
    let _ = fix.tree("late");
    assert!(next_keys(&rx, 15, |k| k.contains(&GitKey::Relist)));
}

#[test]
fn the_common_watcher_ends_when_the_sink_says_stop() {
    let fix = Fix::new();
    let common = crate::git::canonical(&fix.main.join(".git")).unwrap();
    let (tx, rx) = channel();
    spawn_common(common, move |_| tx.send(()).is_ok() && false);
    std::thread::sleep(Duration::from_millis(600));
    fix.commit("m.txt", "m\n");
    assert!(rx.recv_timeout(Duration::from_secs(15)).is_ok());
    fix.commit("n.txt", "n\n");
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err());
}

fn changed(rx: &Receiver<TreeEvent>, secs: u64) -> Option<(Option<Vec<String>>, u64)> {
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(TreeEvent::Changed { names, at }) => Some((names, at)),
        _ => None,
    }
}

#[test]
fn the_row_watcher_names_files_and_skips_noise() {
    let fix = Fix::new();
    let root = crate::git::canonical(&fix.main).unwrap();
    let (tx, rx) = channel();
    spawn_row(root.clone(), |_| false, move |ev| tx.send(ev).is_ok());
    std::thread::sleep(Duration::from_millis(600));
    write_in(&root, "target/debug/x.o", "x");
    write_in(&root, "node_modules/p/i.js", "x");
    write_in(&root, "src/a.rs", "x");
    let (names, at) = changed(&rx, 15).expect("an event");
    let names = names.unwrap();
    assert!(names.contains(&"src/a.rs".to_string()), "{names:?}");
    assert!(names.iter().all(|n| !n.starts_with("target") && !n.starts_with("node_modules")));
    assert!(at > 1_000_000_000);
}

#[test]
fn the_row_watcher_leaves_a_nested_row_to_that_row() {
    let fix = Fix::new();
    let inner = fix.nested("inner");
    let root = crate::git::canonical(&fix.main).unwrap();
    let all: Vec<PathBuf> = vec![root.clone(), inner.clone()];
    let (tx, rx) = channel();
    let own = root.clone();
    spawn_row(root.clone(), move |p| inner_root(&own, &all, p), move |ev| tx.send(ev).is_ok());
    std::thread::sleep(Duration::from_millis(600));
    write_in(&inner, "deep.txt", "x");
    assert!(changed(&rx, 3).is_none());
    write_in(&root, "own.txt", "x");
    let (names, _) = changed(&rx, 15).expect("an event");
    assert_eq!(names, Some(vec!["own.txt".to_string()]));
}

#[test]
fn a_row_that_changes_all_the_time_still_reports_each_second() {
    let fix = Fix::new();
    let root = crate::git::canonical(&fix.main).unwrap();
    let (tx, rx) = channel();
    spawn_row(root.clone(), |_| false, move |ev| tx.send(ev).is_ok());
    std::thread::sleep(Duration::from_millis(600));
    let writer = {
        let root = root.clone();
        std::thread::spawn(move || {
            for n in 0..50 {
                write_in(&root, &format!("f{}.txt", n % 5), &n.to_string());
                std::thread::sleep(Duration::from_millis(60));
            }
        })
    };
    let start = Instant::now();
    assert!(changed(&rx, 10).is_some());
    let first = start.elapsed();
    assert!(first < Duration::from_millis(1800), "{first:?}");
    assert!(changed(&rx, 10).is_some());
    writer.join().unwrap();
}

#[test]
fn a_work_tree_that_cannot_be_watched_says_so() {
    let (tx, rx) = channel();
    spawn_row(PathBuf::from("/no/such/place/here"), |_| false, move |ev| tx.send(ev).is_ok());
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(TreeEvent::Failed)));
}

#[test]
fn a_common_dir_that_cannot_be_watched_says_so() {
    let (tx, rx) = channel();
    spawn_common(PathBuf::from("/no/such/place/here"), move |ev| tx.send(ev).is_ok());
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(GitEvent::Failed)));
}
