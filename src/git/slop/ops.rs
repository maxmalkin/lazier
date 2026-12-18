use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::engine::{Job, Shared, Target};
use super::exec::{
    Ran, WRITE_LIMIT, done, read_ok, read_text, refused, refused_lines, run_plain, write_git,
};
use super::rules::*;
use super::types::*;
use crate::git::{copy_to_clipboard, read};

const QUICK: std::time::Duration = std::time::Duration::from_secs(30);

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn rebase_dir(path: &Path) -> Option<PathBuf> {
    let git_dir = read_text(path, &["rev-parse", "--absolute-git-dir"])?;
    ["rebase-merge", "rebase-apply"]
        .iter()
        .map(|d| Path::new(&git_dir).join(d))
        .find(|p| p.exists())
}

fn started_by(dir: &Path, onto: &str) -> bool {
    std::fs::read_to_string(dir.join("onto")).is_ok_and(|text| text.trim() == onto)
}

fn file_secs(path: &Path) -> u64 {
    let time = std::fs::metadata(path).and_then(|m| m.modified());
    let since = time.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or(0, |d| d.as_secs())
}

fn git_file_time(git_dir: &Path) -> u64 {
    file_secs(&git_dir.join("index")).max(file_secs(&git_dir.join("logs").join("HEAD")))
}

fn in_tmux() -> bool {
    std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
}

struct Guard<'a> {
    shared: &'a Shared,
    id: RowId,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        if let Some(row) = self.shared.lock().rows.get_mut(&self.id) {
            row.busy_cmd = false;
        }
    }
}

impl Shared {
    pub(super) fn target(&self, id: RowId) -> Option<Target> {
        let st = self.lock();
        let row = st.rows.get(&id)?;
        let summary = row.summary.clone()?;
        Some(Target {
            id,
            path: row.meta.path.clone(),
            git_dir: row.meta.git_dir.clone(),
            locked: row.meta.locked,
            branch: summary.branch.clone(),
            main: row.meta.main,
            activity: row.activity.max(summary.last_change),
            summary,
        })
    }

    fn missing(&self, op: Op, id: RowId) -> Done {
        let gone = self.lock().rows.get(&id).is_some_and(|r| r.meta.prunable);
        let text =
            if gone { "the folder is missing; run git worktree prune" } else { "the row is gone" };
        refused(op, Some(id), text.into(), false)
    }

    fn begin(&self, id: RowId) -> Option<Guard<'_>> {
        let mut st = self.lock();
        let row = st.rows.get_mut(&id)?;
        if row.busy_cmd {
            return None;
        }
        row.busy_cmd = true;
        Some(Guard { shared: self, id })
    }

    fn nested_of(&self, path: &Path) -> Vec<String> {
        nested_roots(path, &self.roots.read().unwrap_or_else(|e| e.into_inner()))
    }

    fn dirty_now(&self, path: &Path) -> bool {
        let args = ["status", "--porcelain=v1", "-z", "--untracked-files=all"];
        let Some(out) = super::exec::read_git(path, &args).filter(|o| o.status.success()) else {
            return true;
        };
        let nested = self.nested_of(path);
        parse_porcelain(&out.stdout).iter().any(|p| !under_any(p, &nested))
    }

    fn holder(&self, skip: RowId) -> Option<PathBuf> {
        let st = self.lock();
        let name = &st.base.name;
        let row = st.rows.values().filter(|r| r.meta.id != skip).find(|r| {
            r.summary.as_ref().map_or(r.meta.branch.as_deref(), |s| s.branch.as_deref())
                == Some(name.as_str())
        });
        row.map(|r| r.meta.path.clone())
    }

    fn base_ref(&self, repo: &gix::Repository) -> String {
        let name = self.lock().base.name.clone();
        if read::local_branch(repo, &name) { format!("refs/heads/{name}") } else { name }
    }

    fn base_tip(&self, repo: &gix::Repository) -> Option<String> {
        let base = self.lock().base.name.clone();
        read::ref_id(repo, &base)
    }

    fn live_counts(&self, repo: &gix::Repository, t: &Target, tip: &str) -> (u32, u32, Merge) {
        let Some(head) = read_text(&t.path, &["rev-parse", "HEAD"]) else {
            return (t.summary.ahead, t.summary.behind, Merge::Unknown);
        };
        let ahead = read::count_hidden(repo, &head, tip).unwrap_or(t.summary.ahead);
        let behind = read::count_hidden(repo, tip, &head).unwrap_or(t.summary.behind);
        let merge = match read::merge_conflicts(repo, tip, &head) {
            _ if ahead == 0 => Merge::Nothing,
            Some(c) if c.is_empty() => Merge::Clean,
            Some(c) => Merge::Conflict(c),
            None => Merge::Unknown,
        };
        (ahead, behind, merge)
    }

    fn facts(&self, repo: &gix::Repository, t: &Target, busy: bool, tip: &str) -> Facts {
        let base = self.lock().base.name.clone();
        let (ahead, behind, merge) = self.live_counts(repo, t, tip);
        let conflicts = match &merge {
            Merge::Conflict(paths) => paths.clone(),
            _ => Vec::new(),
        };
        let touched = t.activity.max(git_file_time(&t.git_dir));
        let idle = (touched > 0).then(|| unix_now().saturating_sub(touched));
        let onto = self.base_ref(repo);
        Facts {
            base: base.clone(),
            busy,
            dirty: self.dirty_now(&t.path),
            idle_secs: idle,
            conflicts,
            merge_known: merge != Merge::Unknown,
            ahead,
            behind,
            main: t.main,
            has_branch: t.branch.is_some(),
            is_base: t.branch.as_deref() == Some(base.as_str()),
            merged: read_ok(&t.path, &["merge-base", "--is-ancestor", "HEAD", &onto]),
            base_dirty: self.holder(t.id).is_some_and(|p| self.dirty_now(&p)),
        }
    }

    pub(super) fn rebase_in(&self, path: &Path, onto: &str) -> Ran {
        if rebase_dir(path).is_some() {
            return Ran { ok: false, lines: vec!["a rebase runs in this worktree already".into()] };
        }
        let mut ran = write_git(path, &["rebase", onto], WRITE_LIMIT);
        if ran.ok {
            return ran;
        }
        if rebase_dir(path).is_some_and(|dir| started_by(&dir, onto)) {
            let undo = write_git(path, &["rebase", "--abort"], QUICK);
            let text = if undo.ok { "rebase aborted" } else { "rebase abort failed" };
            ran.lines.push(text.into());
        }
        ran
    }

    pub(super) fn base_holds(&self, wt: &Path) -> bool {
        let base = self.lock().base.name.clone();
        let head = read_text(wt, &["symbolic-ref", "-q", "HEAD"]);
        head.as_deref() == Some(format!("refs/heads/{base}").as_str())
    }

    fn fast_forward(&self, repo: &gix::Repository, t: &Target, branch: &str, tip: &str) -> Ran {
        let base = self.lock().base.name.clone();
        let full = format!("refs/heads/{base}");
        let new = read_text(&t.path, &["rev-parse", "--verify", &format!("refs/heads/{branch}")]);
        let Some(new) = new else {
            return Ran { ok: false, lines: vec!["cannot read the branch id".into()] };
        };
        if self.base_tip(repo).as_deref() != Some(tip) {
            return Ran { ok: false, lines: vec!["the base moved, try again".into()] };
        }
        match self.holder(t.id) {
            Some(wt) if !self.base_holds(&wt) => Ran {
                ok: false,
                lines: vec!["the worktree that holds the base is on another branch now".into()],
            },
            Some(wt) => write_git(
                &wt,
                &["merge", "--ff-only", &format!("refs/heads/{branch}")],
                WRITE_LIMIT,
            ),
            None => write_git(&self.root, &["update-ref", &full, &new, tip], QUICK),
        }
    }

    fn land(&self, repo: &gix::Repository, id: RowId, busy: bool) -> Done {
        let Some(t) = self.target(id) else {
            return self.missing(Op::Land, id);
        };
        let _one = self.land.lock().unwrap_or_else(|e| e.into_inner());
        let Some(_guard) = self.begin(id) else {
            return refused(Op::Land, Some(id), "another command runs for this row".into(), false);
        };
        let base = self.lock().base.name.clone();
        if !read::local_branch(repo, &base) {
            let text = format!(
                "{base} is not a local branch, so lazier cannot move it: make one with \
                 git branch {} {base}",
                base.trim_start_matches("origin/")
            );
            return refused(Op::Land, Some(id), text, false);
        }
        let Some(tip) = self.base_tip(repo) else {
            return refused(Op::Land, Some(id), "cannot read the base".into(), false);
        };
        let facts = self.facts(repo, &t, busy, &tip);
        if let Some(text) = refuse_land(&facts) {
            return refused(Op::Land, Some(id), text, false);
        }
        let Some(branch) = t.branch.clone().filter(|_| read::local_branch(repo, &base)) else {
            return refused(Op::Land, Some(id), "the base is not a local branch".into(), false);
        };
        if facts.behind > 0 {
            let ran = self.rebase_in(&t.path, &tip);
            if !ran.ok {
                return done(Op::Land, Some(id), ran);
            }
        }
        let mut ran = self.fast_forward(repo, &t, &branch, &tip);
        if ran.ok {
            ran.lines.insert(0, format!("landed {branch} into {base}"));
            self.push_lo(Job::Base);
        }
        self.mark(id, super::rows::Hint::Full);
        done(Op::Land, Some(id), ran)
    }

    fn rebase(&self, repo: &gix::Repository, id: RowId, busy: bool) -> Done {
        let Some(t) = self.target(id) else {
            return self.missing(Op::Rebase, id);
        };
        let Some(_guard) = self.begin(id) else {
            return refused(
                Op::Rebase,
                Some(id),
                "another command runs for this row".into(),
                false,
            );
        };
        let Some(tip) = self.base_tip(repo) else {
            return refused(Op::Rebase, Some(id), "cannot read the base".into(), false);
        };
        let facts = self.facts(repo, &t, busy, &tip);
        if let Some(text) = refuse_rebase(&facts) {
            return refused(Op::Rebase, Some(id), text, false);
        }
        let ran = self.rebase_in(&t.path, &tip);
        self.mark(id, super::rows::Hint::Full);
        done(Op::Rebase, Some(id), ran)
    }

    fn rebase_all(&self, repo: &gix::Repository, busy: &[RowId]) {
        let ids: Vec<RowId> = self.lock().rows.keys().copied().collect();
        let mut rows = Vec::new();
        let tip = self.base_tip(repo).unwrap_or_default();
        for id in ids {
            if let Some(t) = self.target(id).filter(|t| t.summary.behind > 0) {
                rows.push((id, self.facts(repo, &t, busy.contains(&id), &tip)));
            }
        }
        let targets = rebase_all_targets(&rows);
        let mut failed = 0;
        for id in &targets {
            let result = self.rebase(repo, *id, false);
            failed += usize::from(!result.ok);
            self.emit(SlopMsg::Done(result));
        }
        let text = format!(
            "{} rebased, {} failed, {} skipped",
            targets.len() - failed,
            failed,
            rows.len() - targets.len()
        );
        let ok = failed == 0;
        let all = Done {
            op: Op::RebaseAll,
            id: None,
            ok,
            refused: false,
            can_force: false,
            output: vec![text],
        };
        self.emit(SlopMsg::Done(all));
    }

    fn remove(&self, repo: &gix::Repository, id: RowId, busy: bool, force: bool) -> Done {
        let Some(t) = self.target(id) else {
            return self.missing(Op::Remove, id);
        };
        let Some(_guard) = self.begin(id) else {
            return refused(
                Op::Remove,
                Some(id),
                "another command runs for this row".into(),
                false,
            );
        };
        if t.locked {
            return refused(
                Op::Remove,
                Some(id),
                "the worktree is locked, unlock it first".into(),
                false,
            );
        }
        let tip = self.base_tip(repo).unwrap_or_default();
        let facts = self.facts(repo, &t, busy, &tip);
        if let Some(no) = refuse_remove(&facts, force) {
            return refused_lines(Op::Remove, Some(id), no.lines, no.can_force);
        }
        let path = t.path.to_string_lossy().into_owned();
        let mut args = vec!["worktree", "remove"];
        args.extend(force.then_some("--force"));
        args.push(&path);
        let mut ran = write_git(&self.root, &args, WRITE_LIMIT);
        let base = self.lock().base.name.clone();
        if let Some(branch) = t.branch.filter(|b| ran.ok && *b != base) {
            let more = write_git(&self.root, &["branch", "-D", &branch], QUICK);
            if !more.ok {
                ran.lines.push("worktree removed, branch kept".into());
            }
            ran.lines.extend(more.lines);
        }
        self.push_lo(Job::Relist);
        done(Op::Remove, Some(id), ran)
    }

    fn new_worktree(&self, repo: &gix::Repository, name: &str) -> Done {
        let fail = |text: String| refused(Op::NewWorktree, None, text, false);
        if let Err(text) = valid_name(name) {
            return fail(text);
        }
        let Some(path) = new_worktree_path(&self.root, name).filter(|p| !p.exists()) else {
            return fail("that directory exists already".into());
        };
        let base = self.base_ref(repo);
        let shown = path.to_string_lossy().into_owned();
        let mut ran =
            write_git(&self.root, &["worktree", "add", "-b", name, &shown, &base], WRITE_LIMIT);
        if ran.ok && in_tmux() {
            let agent = std::env::var("LAZIER_AGENT").ok();
            let more = run_plain("tmux", &tmux_window_args(&path, agent.as_deref()));
            ran.lines.extend(more.lines);
        }
        self.push_lo(Job::Relist);
        done(Op::NewWorktree, None, ran)
    }

    fn tmux(&self, op: Op, pane: &str, args: Vec<Vec<String>>) -> Done {
        if let Some(text) = refuse_tmux(in_tmux(), Some(pane)) {
            return refused(op, None, text, false);
        }
        let mut last = Ran { ok: true, lines: Vec::new() };
        for cmd in args {
            last = run_plain("tmux", &cmd);
            if !last.ok {
                break;
            }
        }
        done(op, None, last)
    }

    fn copy(&self, text: &str) -> Done {
        let ran = match copy_to_clipboard(text) {
            Ok(()) => Ran { ok: true, lines: vec!["copied".into()] },
            Err(e) => Ran { ok: false, lines: vec![e] },
        };
        done(Op::Copy, None, ran)
    }

    pub(super) fn request(self: &Arc<Self>, repo: &gix::Repository, req: Request) {
        let result = match req {
            Request::Commits(id) => return self.commits(repo, id),
            Request::Diff { id, path, seq, split } => return self.diff(id, path, seq, split),
            Request::Conflict { id, path, seq } => return self.conflict(repo, id, path, seq),
            Request::Brief(id) => return self.brief(id),
            Request::Land { id, busy } => self.land(repo, id, busy),
            Request::Rebase { id, busy } => self.rebase(repo, id, busy),
            Request::RebaseAll { busy } => return self.rebase_all(repo, &busy),
            Request::Remove { id, busy, force } => self.remove(repo, id, busy, force),
            Request::NewWorktree { name } => self.new_worktree(repo, &name),
            Request::TmuxSelect { pane } => {
                self.tmux(Op::TmuxSelect, &pane, tmux_select_args(&pane))
            }
            Request::TmuxSend { pane, text } => {
                self.tmux(Op::TmuxSend, &pane, vec![tmux_send_args(&pane, &text)])
            }
            Request::Copy(text) => self.copy(&text),
        };
        self.emit(SlopMsg::Done(result));
    }
}
