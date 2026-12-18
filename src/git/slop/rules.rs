use std::path::{Path, PathBuf};

use super::types::RowId;

pub const RECENT_SECS: u64 = 30;
const BUSY: &str =
    "the agent works or waits; if it stopped, run `lazier report done` in that worktree";

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub base: String,
    pub busy: bool,
    pub dirty: bool,
    pub idle_secs: Option<u64>,
    pub conflicts: Vec<String>,
    pub merge_known: bool,
    pub ahead: u32,
    pub behind: u32,
    pub main: bool,
    pub has_branch: bool,
    pub is_base: bool,
    pub merged: bool,
    pub base_dirty: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub lines: Vec<String>,
    pub can_force: bool,
}

fn say(text: &str) -> Option<String> {
    Some(text.to_string())
}

fn shared_refusal(f: &Facts) -> Option<String> {
    if !f.has_branch {
        return say("this worktree has no branch");
    }
    if f.is_base {
        return say("this is the base branch");
    }
    if f.busy {
        return say(BUSY);
    }
    if f.dirty {
        return say("the worktree has uncommitted changes");
    }
    if !f.conflicts.is_empty() {
        return Some(format!(
            "it clashes with the base in {} files, copy the brief",
            f.conflicts.len()
        ));
    }
    if !f.merge_known {
        return say("the merge check is not done yet");
    }
    None
}

fn recent_change(f: &Facts) -> Option<String> {
    let secs = f.idle_secs.filter(|s| *s < RECENT_SECS)?;
    Some(format!("a file changed {secs} s ago"))
}

pub fn refuse_land(f: &Facts) -> Option<String> {
    if f.has_branch && !f.is_base && f.ahead == 0 {
        return say("no commits to land");
    }
    if let Some(text) = recent_change(f) {
        return Some(text);
    }
    if let Some(text) = shared_refusal(f) {
        return Some(text);
    }
    if f.base_dirty {
        return say("the worktree that holds the base has uncommitted changes");
    }
    None
}

pub fn refuse_rebase(f: &Facts) -> Option<String> {
    if f.has_branch && !f.is_base && f.behind == 0 {
        return say("already up to date with the base");
    }
    if let Some(text) = recent_change(f) {
        return Some(text);
    }
    shared_refusal(f)
}

fn unmerged_reason(f: &Facts) -> String {
    match f.ahead {
        0 => format!("the branch is not merged into {}", f.base),
        1 => format!("1 commit not on {}", f.base),
        n => format!("{n} commits not on {}", f.base),
    }
}

pub fn refuse_remove(f: &Facts, force: bool) -> Option<Refusal> {
    let hard = |text: &str| Some(Refusal { lines: vec![text.to_string()], can_force: false });
    if f.main {
        return hard("this is the main worktree");
    }
    if f.busy {
        return hard(BUSY);
    }
    let mut lines = Vec::new();
    lines.extend((f.dirty && !force).then(|| "uncommitted changes".to_string()));
    lines.extend((!f.merged && !force).then(|| unmerged_reason(f)));
    (!lines.is_empty()).then_some(Refusal { lines, can_force: true })
}

pub fn rebase_all_targets(rows: &[(RowId, Facts)]) -> Vec<RowId> {
    rows.iter()
        .filter(|(_, f)| f.behind > 0 && refuse_rebase(f).is_none())
        .map(|(id, _)| *id)
        .collect()
}

pub fn valid_name(name: &str) -> Result<(), String> {
    let bad = name.is_empty()
        || name.starts_with(['-', '.', '/'])
        || name.ends_with(['.', '/'])
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name == "@"
        || name.ends_with(".lock")
        || name.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c));
    if bad { Err(format!("\"{name}\" is not a good branch name")) } else { Ok(()) }
}

pub fn new_worktree_path(main: &Path, name: &str) -> Option<PathBuf> {
    let dir = main.file_name()?.to_str()?;
    let flat = name.replace('/', "-");
    if matches!(dir, ".bare" | ".git") {
        return Some(main.parent()?.join(flat));
    }
    let dir = dir.strip_suffix(".git").unwrap_or(dir);
    Some(main.parent()?.join(format!("{dir}-{flat}")))
}

pub fn pick_base(
    origin: Option<String>,
    has: impl Fn(&str) -> bool,
    remote: impl Fn(&str) -> bool,
    current: Option<String>,
) -> Option<String> {
    let names = || origin.as_deref().into_iter().chain(["main", "master"]);
    let local = names().find(|b| has(b)).map(str::to_string);
    let far = || names().find(|b| remote(b)).map(|b| format!("origin/{b}"));
    local.or_else(far).or(current)
}

pub fn pane_ok(pane: &str) -> bool {
    pane.strip_prefix('%').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn refuse_tmux(in_tmux: bool, pane: Option<&str>) -> Option<String> {
    if !in_tmux {
        return say("lazier does not run inside tmux, so it cannot reach the pane");
    }
    match pane {
        None => say("the agent did not tell its tmux pane"),
        Some(p) if !pane_ok(p) => Some(format!("\"{p}\" is not a tmux pane")),
        Some(_) => None,
    }
}

pub fn tmux_select_args(pane: &str) -> Vec<Vec<String>> {
    ["select-window", "select-pane"]
        .iter()
        .map(|c| vec![c.to_string(), "-t".to_string(), pane.to_string()])
        .collect()
}

pub fn tmux_send_args(pane: &str, text: &str) -> Vec<String> {
    let plain: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let mut flat: String = plain.chars().filter(|c| !c.is_control()).collect();
    flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.ends_with(';') {
        flat.push(' ');
    }
    ["send-keys", "-t", pane, "-l", "--"].iter().map(|s| s.to_string()).chain([flat]).collect()
}

pub fn tmux_window_args(path: &Path, agent: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = ["new-window", "-c"].iter().map(|s| s.to_string()).collect();
    args.push(path.to_string_lossy().into_owned());
    args.extend(agent.filter(|a| !a.trim().is_empty()).map(str::to_string));
    args
}

pub fn short(id: &str) -> String {
    id.chars().take(7).collect()
}

pub fn inner_root(own: &Path, roots: &[PathBuf], path: &Path) -> bool {
    roots.iter().any(|r| r != own && r.starts_with(own) && path.starts_with(r))
}

pub fn under_any(rel: &str, roots: &[String]) -> bool {
    let path = Path::new(rel.trim_end_matches('/'));
    roots.iter().any(|r| path.starts_with(r))
}

pub fn nested_roots(root: &Path, all: &[PathBuf]) -> Vec<String> {
    all.iter()
        .filter(|other| other.as_path() != root)
        .filter_map(|other| other.strip_prefix(root).ok())
        .filter_map(|rel| rel.to_str().map(|s| s.replace('\\', "/")))
        .collect()
}

pub fn parse_porcelain(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut fields = raw.split(|b| *b == 0).filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        if matches!(field[0], b'R' | b'C') || matches!(field[1], b'R' | b'C') {
            fields.next();
        }
        out.push(String::from_utf8_lossy(&field[3..]).into_owned());
    }
    out
}

pub fn parse_numstat(raw: &[u8]) -> Vec<(String, u32, u32)> {
    raw.split(|b| *b == 0)
        .filter_map(|rec| {
            let text = String::from_utf8_lossy(rec);
            let mut parts = text.splitn(3, '\t');
            let added = parts.next()?;
            let removed = parts.next()?;
            let path = parts.next()?.to_string();
            Some((path, added.parse().unwrap_or(0), removed.parse().unwrap_or(0)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Facts {
        Facts {
            has_branch: true,
            merge_known: true,
            ahead: 2,
            behind: 1,
            merged: false,
            idle_secs: Some(600),
            ..Facts::default()
        }
    }

    #[test]
    fn a_ready_row_lands_and_rebases() {
        assert_eq!(refuse_land(&ready()), None);
        assert_eq!(refuse_rebase(&ready()), None);
    }

    #[test]
    fn land_waits_while_a_file_changed_in_the_last_thirty_seconds() {
        let f = Facts { idle_secs: Some(5), ..ready() };
        assert_eq!(refuse_land(&f).as_deref(), Some("a file changed 5 s ago"));
        assert_eq!(refuse_land(&Facts { idle_secs: Some(RECENT_SECS), ..ready() }), None);
        assert_eq!(refuse_land(&Facts { idle_secs: None, ..ready() }), None);
    }

    #[test]
    fn land_refuses_a_busy_agent() {
        let f = Facts { busy: true, ..ready() };
        assert_eq!(refuse_land(&f).as_deref(), Some(BUSY));
        assert!(refuse_rebase(&f).is_some());
    }

    #[test]
    fn land_and_rebase_refuse_uncommitted_changes() {
        let f = Facts { dirty: true, ..ready() };
        assert!(refuse_land(&f).unwrap().contains("uncommitted"));
        assert!(refuse_rebase(&f).unwrap().contains("uncommitted"));
    }

    #[test]
    fn land_and_rebase_refuse_a_clash() {
        let f = Facts { conflicts: vec!["a.txt".into()], ..ready() };
        assert!(refuse_land(&f).unwrap().contains("clashes"));
        assert!(refuse_rebase(&f).unwrap().contains("brief"));
    }

    #[test]
    fn an_unknown_merge_check_refuses() {
        let f = Facts { merge_known: false, ..ready() };
        assert!(refuse_land(&f).is_some());
        assert!(refuse_rebase(&f).is_some());
    }

    #[test]
    fn land_needs_commits_and_rebase_needs_a_gap() {
        assert!(refuse_land(&Facts { ahead: 0, ..ready() }).unwrap().contains("no commits"));
        assert!(refuse_rebase(&Facts { behind: 0, ..ready() }).unwrap().contains("up to date"));
        assert_eq!(refuse_land(&Facts { behind: 0, ..ready() }), None);
    }

    #[test]
    fn rebase_refuses_a_file_that_changed_a_moment_ago() {
        let f = Facts { idle_secs: Some(5), ..ready() };
        assert!(refuse_rebase(&f).unwrap().contains("5 s"));
        assert_eq!(refuse_rebase(&Facts { idle_secs: Some(RECENT_SECS), ..ready() }), None);
    }

    #[test]
    fn land_refuses_a_dirty_base_worktree() {
        let f = Facts { base_dirty: true, ..ready() };
        assert!(refuse_land(&f).unwrap().contains("holds the base"));
    }

    #[test]
    fn the_base_and_a_detached_row_do_not_land() {
        assert!(refuse_land(&Facts { is_base: true, ..ready() }).is_some());
        assert!(refuse_land(&Facts { has_branch: false, ..ready() }).is_some());
    }

    #[test]
    fn remove_never_takes_the_main_worktree() {
        let f = Facts { main: true, merged: true, ..ready() };
        assert_eq!(
            refuse_remove(&f, true),
            Some(Refusal { lines: vec!["this is the main worktree".into()], can_force: false })
        );
    }

    #[test]
    fn remove_refuses_dirty_and_unmerged_until_forced() {
        let dirty = Facts { dirty: true, merged: true, ..ready() };
        assert!(refuse_remove(&dirty, false).unwrap().can_force);
        assert_eq!(refuse_remove(&dirty, true), None);
        let open = Facts { merged: false, ahead: 0, base: "main".into(), ..ready() };
        assert!(refuse_remove(&open, false).unwrap().lines[0].contains("not merged"));
        assert_eq!(refuse_remove(&open, true), None);
        assert_eq!(refuse_remove(&Facts { merged: true, ..ready() }, false), None);
    }

    #[test]
    fn remove_names_every_reason_until_forced() {
        let f = Facts { dirty: true, ahead: 1, base: "main".into(), ..ready() };
        let no = refuse_remove(&f, false).unwrap();
        assert_eq!(no.lines, ["uncommitted changes", "1 commit not on main"]);
        assert!(no.can_force);
        let two = Facts { ahead: 3, ..f };
        assert_eq!(refuse_remove(&two, false).unwrap().lines[1], "3 commits not on main");
    }

    #[test]
    fn remove_refuses_a_busy_agent_even_when_forced() {
        let f = Facts { busy: true, merged: true, ..ready() };
        assert!(!refuse_remove(&f, true).unwrap().can_force);
    }

    #[test]
    fn rebase_all_picks_the_rows_that_can_move() {
        let rows = vec![
            (1, ready()),
            (2, Facts { busy: true, ..ready() }),
            (3, Facts { behind: 0, ..ready() }),
            (4, Facts { dirty: true, ..ready() }),
            (5, ready()),
        ];
        assert_eq!(rebase_all_targets(&rows), vec![1, 5]);
    }

    #[test]
    fn branch_names_are_checked() {
        for good in ["fix-1", "feat/login", "a_b.c"] {
            assert_eq!(valid_name(good), Ok(()), "{good}");
        }
        for bad in ["", "-x", "a b", "a..b", "a/", "x.lock", ".x", "a:b", "a~1", "@", "a@{u}"] {
            assert!(valid_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_new_worktree_sits_next_to_the_main_one() {
        let path = new_worktree_path(Path::new("/w/lazier"), "fix-1").unwrap();
        assert_eq!(path, Path::new("/w/lazier-fix-1"));
        let flat = new_worktree_path(Path::new("/w/lazier"), "feat/x").unwrap();
        assert_eq!(flat, Path::new("/w/lazier-feat-x"));
        let bare = new_worktree_path(Path::new("/w/lazier.git"), "fix-1").unwrap();
        assert_eq!(bare, Path::new("/w/lazier-fix-1"));
        let inside = new_worktree_path(Path::new("/w/lazier/.bare"), "fix-1").unwrap();
        assert_eq!(inside, Path::new("/w/lazier/fix-1"));
    }

    #[test]
    fn the_default_base_follows_the_order() {
        let has = |names: &'static [&'static str]| move |b: &str| names.contains(&b);
        let none = has(&[]);
        let cur = Some("work".to_string());
        let pick = |origin: Option<&str>, local, remote, current: Option<String>| {
            pick_base(origin.map(str::to_string), local, remote, current)
        };
        assert_eq!(
            pick(Some("dev"), has(&["dev", "main"]), none, cur.clone()).as_deref(),
            Some("dev")
        );
        assert_eq!(pick(Some("dev"), has(&["main"]), none, cur.clone()).as_deref(), Some("main"));
        assert_eq!(pick(None, has(&["master", "x"]), none, cur.clone()).as_deref(), Some("master"));
        assert_eq!(
            pick(None, has(&["main", "master"]), none, cur.clone()).as_deref(),
            Some("main")
        );
        assert_eq!(pick(None, none, none, cur.clone()).as_deref(), Some("work"));
        assert_eq!(pick(None, none, none, None), None);
        let far = has(&["dev", "main"]);
        assert_eq!(pick(Some("dev"), none, far, cur.clone()).as_deref(), Some("origin/dev"));
        assert_eq!(pick(None, none, far, cur.clone()).as_deref(), Some("origin/main"));
        assert_eq!(pick(None, has(&["master"]), far, cur).as_deref(), Some("master"));
    }

    #[test]
    fn tmux_commands_are_built_from_the_facts() {
        assert_eq!(refuse_tmux(true, Some("%3")), None);
        assert!(refuse_tmux(false, Some("%3")).unwrap().contains("tmux"));
        assert!(refuse_tmux(true, None).unwrap().contains("pane"));
        assert!(refuse_tmux(true, Some("-x")).is_some());
        assert_eq!(
            tmux_select_args("%3"),
            vec![vec!["select-window", "-t", "%3"], vec!["select-pane", "-t", "%3"]]
        );
        assert_eq!(
            tmux_send_args("%3", "a\nb  c"),
            vec!["send-keys", "-t", "%3", "-l", "--", "a b c"]
        );
        assert_eq!(
            tmux_window_args(Path::new("/w/x"), Some("claude")),
            vec!["new-window", "-c", "/w/x", "claude"]
        );
        assert_eq!(tmux_window_args(Path::new("/w/x"), None), vec!["new-window", "-c", "/w/x"]);
    }

    #[test]
    fn tmux_text_has_no_control_bytes_and_no_final_semicolon() {
        let args = tmux_send_args("%3", "a\u{1b}[31m b\u{3}c\td\r\ne\u{7f}f \u{85}g");
        assert_eq!(args[5], "a[31m bc d ef g");
        assert!(!args[5].chars().any(|c| c.is_control()));
        assert_eq!(tmux_send_args("%3", "go;")[5], "go; ");
        assert_eq!(tmux_send_args("%3", "go;  \n")[5], "go; ");
    }

    #[test]
    fn nested_paths_belong_to_the_inner_row() {
        let main = PathBuf::from("/r/app");
        let all = vec![
            main.clone(),
            PathBuf::from("/r/app/.claude/worktrees/a"),
            PathBuf::from("/r/app-b"),
        ];
        let nested = nested_roots(&main, &all);
        assert_eq!(nested, vec![".claude/worktrees/a"]);
        assert!(under_any(".claude/worktrees/a", &nested));
        assert!(under_any(".claude/worktrees/a/", &nested));
        assert!(under_any(".claude/worktrees/a/src/x.rs", &nested));
        assert!(!under_any(".claude/worktrees/ab/x", &nested));
        assert!(!under_any("src/x.rs", &nested));
        assert!(nested_roots(&all[1], &all).is_empty());
    }

    #[test]
    fn porcelain_names_skip_the_rename_source() {
        let raw = b" M a.txt\0?? dir/\0R  new.txt\0old.txt\0A  b b.txt\0";
        assert_eq!(parse_porcelain(raw), vec!["a.txt", "dir/", "new.txt", "b b.txt"]);
        assert!(parse_porcelain(b"").is_empty());
    }

    #[test]
    fn numstat_reads_counts_and_binary_marks() {
        let raw = b"3\t1\ta.txt\0-\t-\timg.png\0";
        assert_eq!(
            parse_numstat(raw),
            vec![("a.txt".to_string(), 3, 1), ("img.png".to_string(), 0, 0)]
        );
    }
}
