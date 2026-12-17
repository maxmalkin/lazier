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
