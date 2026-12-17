use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use super::exec::read_git;
use super::rules::{parse_numstat, under_any};
use super::types::{FileChange, Merge, RowMeta, Summary};
use crate::git::read::{self, TreeChange};
use crate::git::{FileEntry, Resp};

pub type Marks = BTreeMap<String, (char, char)>;

const NUMSTAT_PATHS: usize = 200;
const COUNT_LIMIT: u64 = 1 << 20;
const MTIME_FILES: usize = 300;

#[derive(Clone)]
pub struct Base {
    pub name: String,
    pub id: String,
}

#[derive(Clone)]
pub struct Committed {
    pub head: String,
    pub base: String,
    pub merge_base: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<TreeChange>,
    pub merge: Merge,
}

#[derive(Default)]
pub struct Cache {
    pub committed: Option<Committed>,
    pub marks: Option<Marks>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hint {
    Full,
    Paths(Vec<String>),
}

impl Hint {
    pub fn join(self, other: Hint) -> Hint {
        match (self, other) {
            (Hint::Paths(mut a), Hint::Paths(b)) => {
                a.extend(b);
                a.sort();
                a.dedup();
                Hint::Paths(a)
            }
            _ => Hint::Full,
        }
    }
}

pub struct Job<'a> {
    pub repo: &'a gix::Repository,
    pub meta: &'a RowMeta,
    pub base: &'a Base,
    pub nested: &'a [String],
    pub hint: Hint,
}

fn merge_state(repo: &gix::Repository, base: &str, head: &str, ahead: u32, has_mb: bool) -> Merge {
    if ahead == 0 {
        return Merge::Nothing;
    }
    if !has_mb {
        return Merge::Unknown;
    }
    match read::merge_conflicts(repo, base, head) {
        Some(c) if c.is_empty() => Merge::Clean,
        Some(c) => Merge::Conflict(c),
        None => Merge::Unknown,
    }
}

pub fn committed_part(repo: &gix::Repository, head: &str, base: &str) -> Committed {
    let mb = read::merge_base(repo, head, base);
    let ahead = read::count_hidden(repo, head, base).unwrap_or(0);
    let behind = read::count_hidden(repo, base, head).unwrap_or(0);
    let changes = match &mb {
        Some(m) if m != head => read::tree_changes(repo, m, head).unwrap_or_default(),
        _ => Vec::new(),
    };
    let merge = merge_state(repo, base, head, ahead, mb.is_some());
    Committed {
        head: head.to_string(),
        base: base.to_string(),
        merge_base: mb,
        ahead,
        behind,
        changes,
        merge,
    }
}

fn keep(files: Vec<FileEntry>, nested: &[String]) -> impl Iterator<Item = (String, (char, char))> {
    let nested = nested.to_vec();
    files
        .into_iter()
        .filter(move |f| !under_any(&f.path, &nested))
        .map(|f| (f.path, (f.index, f.work)))
}

fn forget(marks: &mut Marks, scanned: &[String]) {
    marks.retain(|path, _| {
        !scanned
            .iter()
            .any(|s| path == s || path.starts_with(&format!("{}/", s.trim_end_matches('/'))))
    });
}

pub fn marks_of(
    wt: &gix::Repository,
    hint: &Hint,
    mut prev: Option<Marks>,
    nested: &[String],
) -> Marks {
    if let Hint::Paths(paths) = hint
        && let Some(mut marks) = prev.take()
    {
        if let Some(Resp::StatusPaths { scanned, files }) = read::status_paths(wt, paths) {
            forget(&mut marks, &scanned);
            marks.extend(keep(files, nested));
            return marks;
        }
        prev = Some(marks);
    }
    match read::status(wt) {
        Some(Resp::Status(files)) => keep(files, nested).collect(),
        _ => prev.unwrap_or_default(),
    }
}

pub fn line_count(path: &Path) -> u32 {
    let regular = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file());
    if !regular {
        return 0;
    }
    let mut data = Vec::new();
    let Ok(file) = std::fs::File::open(path) else { return 0 };
    if file.take(COUNT_LIMIT).read_to_end(&mut data).is_err() {
        return 0;
    }
    if data.iter().take(8000).any(|b| *b == 0) {
        return 0;
    }
    let lines = data.iter().filter(|b| **b == b'\n').count();
    (lines + usize::from(data.last().is_some_and(|b| *b != b'\n'))) as u32
}

pub fn numstat(wt: &Path, mb: &str, marks: &Marks) -> Option<BTreeMap<String, (u32, u32)>> {
    let tracked: Vec<&str> =
        marks.iter().filter(|(_, m)| m.1 != '?').map(|(p, _)| p.as_str()).collect();
    if tracked.is_empty() {
        return Some(BTreeMap::new());
    }
    let mut args = vec!["diff", "--numstat", "-z", "--no-renames", mb];
    if tracked.len() <= NUMSTAT_PATHS {
        args.push("--");
        args.extend(tracked);
    }
    let out = read_git(wt, &args).filter(|o| o.status.success())?;
    Some(parse_numstat(&out.stdout).into_iter().map(|(p, a, r)| (p, (a, r))).collect())
}

fn state_of(entry: Option<char>, mark: (char, char)) -> char {
    let has = |c: char| mark.0 == c || mark.1 == c;
    if mark.1 == '?' {
        'A'
    } else if has('D') {
        'D'
    } else if has('U') {
        'U'
    } else if let Some(kind) = entry {
        kind
    } else if has('A') {
        'A'
    } else {
        'M'
    }
}

pub fn build_files(
    changes: &[TreeChange],
    marks: &Marks,
    nums: Option<&BTreeMap<String, (u32, u32)>>,
    untracked: impl Fn(&str) -> u32,
) -> Vec<FileChange> {
    let mut map: BTreeMap<String, FileChange> = changes
        .iter()
        .map(|c| {
            let file = FileChange {
                path: c.path.clone(),
                status: c.kind,
                committed: true,
                staged: false,
                work: false,
                added: c.added,
                removed: c.removed,
            };
            (c.path.clone(), file)
        })
        .collect();
    for (path, mark) in marks {
        let old = map.remove(path);
        let gone = mark.0 == 'D' || mark.1 == 'D';
        if gone && old.as_ref().is_some_and(|o| o.status == 'A') {
            continue;
        }
        let counts = match (mark.1, nums.and_then(|n| n.get(path))) {
            ('?', _) => (untracked(path), 0),
            (_, Some(c)) => *c,
            (_, None) if nums.is_some() => continue,
            _ => old.as_ref().map_or((0, 0), |o| (o.added, o.removed)),
        };
        let status = state_of(old.as_ref().map(|o| o.status), *mark);
        let staged = mark.0 != ' ' && mark.0 != '?';
        let file = FileChange {
            path: path.clone(),
            status,
            committed: old.is_some(),
            staged,
            work: mark.1 != ' ',
            added: counts.0,
            removed: counts.1,
        };
        map.insert(path.clone(), file);
    }
    map.into_values().collect()
}

fn last_change(root: &Path, marks: &Marks) -> u64 {
    marks
        .keys()
        .take(MTIME_FILES)
        .filter_map(|p| std::fs::metadata(root.join(p)).ok()?.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .max()
        .unwrap_or(0)
}

fn empty(meta: &RowMeta, branch: Option<String>) -> Summary {
    Summary {
        id: meta.id,
        branch,
        head: String::new(),
        merge_base: String::new(),
        ahead: 0,
        behind: 0,
        files: Vec::new(),
        added: 0,
        removed: 0,
        dirty: false,
        last_change: 0,
        merge: Merge::Unknown,
    }
}

fn committed_cached(job: &Job<'_>, head: &str, cache: &mut Cache) -> Committed {
    match &cache.committed {
        Some(c) if c.head == head && c.base == job.base.id => c.clone(),
        _ => {
            let fresh = committed_part(job.repo, head, &job.base.id);
            cache.committed = Some(fresh.clone());
            fresh
        }
    }
}

pub fn compute(job: Job<'_>, cache: &mut Cache) -> Summary {
    let Ok(wt) = gix::open(&job.meta.path) else { return empty(job.meta, None) };
    let branch = read::head_name(&wt);
    let Some(head) = wt.head_id().ok().map(|i| i.to_string()) else {
        return empty(job.meta, branch);
    };
    let committed = committed_cached(&job, &head, cache);
    let marks = marks_of(&wt, &job.hint, cache.marks.take(), job.nested);
    let nums = committed.merge_base.as_ref().and_then(|mb| numstat(&job.meta.path, mb, &marks));
    let files = build_files(&committed.changes, &marks, nums.as_ref(), |p| {
        line_count(&job.meta.path.join(p))
    });
    let (added, removed) = files.iter().fold((0, 0), |a, f| (a.0 + f.added, a.1 + f.removed));
    let summary = Summary {
        id: job.meta.id,
        branch,
        head: head.clone(),
        merge_base: committed.merge_base.clone().unwrap_or_default(),
        ahead: committed.ahead,
        behind: committed.behind,
        files,
        added,
        removed,
        dirty: !marks.is_empty(),
        last_change: last_change(&job.meta.path, &marks),
        merge: committed.merge,
    };
    cache.marks = Some(marks);
    summary
}
