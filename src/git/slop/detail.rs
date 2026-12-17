use std::path::Path;
use std::sync::Arc;

use super::engine::{Shared, Target};
use super::exec::read_git;
use super::rules::short;
use super::types::*;
use crate::git::read;

const TEXT_LIMIT: usize = 1 << 20;

fn cut(mut text: String) -> String {
    if text.len() > TEXT_LIMIT {
        let mut end = TEXT_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n... the rest is cut\n");
    }
    text
}

fn diff_text(wt: &Path, args: &[&str]) -> String {
    let mut all = vec!["diff", "--no-color", "--no-ext-diff"];
    all.extend(args);
    let out = read_git(wt, &all);
    out.map(|o| cut(String::from_utf8_lossy(&o.stdout).into_owned())).unwrap_or_default()
}

fn untracked_diff(wt: &Path, path: &str) -> String {
    diff_text(wt, &["--no-index", "--", "/dev/null", path])
}

fn is_untracked(summary: &Summary, path: &str) -> bool {
    let hit = summary.files.iter().find(|f| f.path == path);
    hit.is_some_and(|f| f.status == 'A' && !f.committed && !f.staged && f.work)
}

impl Shared {
    pub(super) fn commits(&self, repo: &gix::Repository, id: RowId) {
        let Some(t) = self.target(id) else { return };
        let base = self.lock().base.id.clone();
        let list = read::commits_between(repo, &t.summary.head, &base);
        let commits = list
            .into_iter()
            .map(|c| CommitLine { id: c.id, subject: c.subject, time: c.time })
            .collect();
        self.emit(SlopMsg::Commits { id, commits });
    }

    pub(super) fn diff(&self, id: RowId, path: String, seq: u64, split: bool) {
        let Some(t) = self.target(id) else { return };
        let (wt, mb) = (t.path.as_path(), t.summary.merge_base.as_str());
        let loose = is_untracked(&t.summary, &path);
        let vs_base =
            if loose { untracked_diff(wt, &path) } else { diff_text(wt, &[mb, "--", &path]) };
        let (mut committed, mut work) = (String::new(), String::new());
        if split && loose {
            work = vs_base.clone();
        } else if split {
            committed = diff_text(wt, &[mb, "HEAD", "--", &path]);
            work = diff_text(wt, &["HEAD", "--", &path]);
        }
        let reply = DiffReply { id, seq, path, vs_base, committed, work };
        self.emit(SlopMsg::Diff(Box::new(reply)));
    }

    pub(super) fn conflict(&self, repo: &gix::Repository, id: RowId, path: String, seq: u64) {
        let Some(t) = self.target(id) else { return };
        let base = self.lock().base.id.clone();
        let text = read::merge_text(repo, &base, &t.summary.head, &path);
        self.emit(SlopMsg::Conflict { id, seq, path, text });
    }

    pub(super) fn brief(&self, id: RowId) {
        let Some(t) = self.target(id) else { return };
        let conflicts = match &t.summary.merge {
            Merge::Conflict(paths) => paths.clone(),
            _ => Vec::new(),
        };
        let base = self.base_info();
        let commits = base_commits_touching(&t.path, &t.summary.merge_base, &base.id, &conflicts);
        let branch = t.branch.clone().unwrap_or_else(|| short(&t.summary.head));
        let reply = BriefReply { id, branch, base, conflicts, commits };
        self.emit(SlopMsg::Brief(Box::new(reply)));
    }
}

pub fn base_commits_touching(
    wt: &Path,
    merge_base: &str,
    base: &str,
    paths: &[String],
) -> Vec<CommitLine> {
    if paths.is_empty() || merge_base.is_empty() {
        return Vec::new();
    }
    let range = format!("{merge_base}..{base}");
    let mut args = vec!["log", "--no-color", "--format=%h%x09%ct%x09%s", range.as_str(), "--"];
    args.extend(paths.iter().map(String::as_str));
    let Some(out) = read_git(wt, &args).filter(|o| o.status.success()) else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let id = parts.next()?.to_string();
            let time = parts.next()?.parse().unwrap_or(0);
            Some(CommitLine { id, subject: parts.next()?.to_string(), time })
        })
        .collect()
}
