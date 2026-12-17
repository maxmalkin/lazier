//! Watch the .git directory. Send a refresh message when HEAD, the index,
//! or a reference changes.
// Watch .git only, not the worktree. A recursive worktree watch makes too
// many file handles on a large repository. The worktree state refreshes
// after each command and on the r key.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

use crate::event::{Msg, Out};

fn interesting(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "HEAD" || name == "index" || path.components().any(|c| c.as_os_str() == "refs")
}

pub fn spawn(git_dir: PathBuf, tx: Out) -> Stopper {
    let (wtx, wrx) = std::sync::mpsc::channel::<bool>();
    let stopper = wtx.clone();
    std::thread::spawn(move || {
        let Ok(mut watcher) =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res
                    && ev.paths.iter().any(|p| interesting(p))
                {
                    let _ = wtx.send(true);
                }
            })
        else {
            return;
        };
        if watcher.watch(&git_dir, RecursiveMode::Recursive).is_err() {
            return;
        }
        // Collect event bursts. Send one refresh for each burst.
        while wrx.recv() == Ok(true) {
            let mut stop = false;
            while let Ok(more) = wrx.recv_timeout(Duration::from_millis(200)) {
                stop |= !more;
            }
            if stop || tx.send(Msg::Refresh).is_err() {
                break;
            }
        }
    });
    Stopper(Box::new(move || {
        let _ = stopper.send(false);
    }))
}

/// The most paths to carry in one message. Past this it is cheaper to look
/// at the whole work tree than to name every path.
const MAX_PATHS: usize = 300;

/// Watch the work tree and name the files that changed. The status scan can
/// then look at those files only, which is far less work than a walk of a
/// large work tree.
///
/// The watch may fail, and events may be lost when many files change at
/// once. Both cases send `None`, which asks for a full scan.
pub fn spawn_worktree(root: PathBuf, tx: Out) -> Stopper {
    let (wtx, wrx) = std::sync::mpsc::channel::<Note>();
    let stopper = wtx.clone();
    std::thread::spawn(move || {
        let Ok(mut watcher) =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                match res {
                    Ok(ev) => {
                        // The watcher lost events, thus what changed is unknown.
                        if matches!(ev.kind, notify::EventKind::Other) {
                            let _ = wtx.send(Note::Unknown);
                            return;
                        }
                        for p in ev.paths {
                            let _ = wtx.send(Note::Path(p));
                        }
                    }
                    // An error leaves the truth unknown, thus ask for a full scan.
                    Err(_) => {
                        let _ = wtx.send(Note::Unknown);
                    }
                }
            })
        else {
            return;
        };
        // A work tree that cannot be watched keeps the old behaviour: every
        // refresh looks at every file.
        if watcher.watch(&root, RecursiveMode::Recursive).is_err() {
            return;
        }
        while let Ok(first) = wrx.recv() {
            let mut paths = Vec::new();
            let mut unknown = false;
            let mut stop = false;
            let mut take = |note: Note| match note {
                Note::Path(p) => paths.push(p),
                Note::Unknown => unknown = true,
                Note::Stop => stop = true,
            };
            take(first);
            // Collect the burst that follows one save in an editor.
            while let Ok(next) = wrx.recv_timeout(Duration::from_millis(150)) {
                take(next);
            }
            if stop {
                return;
            }
            let names = (!unknown).then(|| relative_names(&root, paths)).flatten();
            if tx.send(Msg::Dirty(names)).is_err() {
                return;
            }
        }
    });
    Stopper(Box::new(move || {
        let _ = stopper.send(Note::Stop);
    }))
}

/// Turn the paths into names under the root. None means the set is not
/// usable, thus the caller must look at every file.
fn relative_names(root: &Path, paths: Vec<PathBuf>) -> Option<Vec<String>> {
    let real_root = root.canonicalize().ok();
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        // Work inside .git is not work-tree content.
        if p.components().any(|c| c.as_os_str() == ".git") {
            continue;
        }
        let rel = p
            .strip_prefix(root)
            .ok()
            .or_else(|| real_root.as_deref().and_then(|r| p.strip_prefix(r).ok()))?;
        let name = rel.to_str()?;
        if name.is_empty() {
            continue;
        }
        out.push(name.to_string());
        if out.len() > MAX_PATHS {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

const QUIET: Duration = Duration::from_millis(150);
const MAX_WAIT: Duration = Duration::from_secs(1);
const SKIPPED_DIRS: [&str; 2] = ["target", "node_modules"];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GitKey {
    Row(String),
    Agent(String),
    Branch(String),
    Refs,
    Relist,
}

pub enum GitEvent {
    Keys(HashSet<GitKey>),
    Failed,
}

pub enum TreeEvent {
    Changed { names: Option<Vec<String>>, at: u64 },
    Failed,
}

fn parts(rel: &Path) -> Vec<&str> {
    rel.components().filter_map(|c| c.as_os_str().to_str()).collect()
}

fn row_file(name: &str) -> bool {
    matches!(
        name,
        "HEAD"
            | "index"
            | "MERGE_HEAD"
            | "CHERRY_PICK_HEAD"
            | "REBASE_HEAD"
            | "rebase-merge"
            | "rebase-apply"
    )
}

fn inside(name: &str, rest: &[&str]) -> Option<GitKey> {
    match rest {
        ["lazier"] => Some(GitKey::Agent(name.to_string())),
        ["lazier", file, ..] if *file == "agent.jsonl" || *file == "agent.jsonl.1" => {
            Some(GitKey::Agent(name.to_string()))
        }
        [first, ..] if row_file(first) => Some(GitKey::Row(name.to_string())),
        ["refs", "heads", branch @ ..] if name.is_empty() && !branch.is_empty() => {
            Some(GitKey::Branch(branch.join("/")))
        }
        ["refs", ..] | ["packed-refs"] if name.is_empty() => Some(GitKey::Refs),
        _ => None,
    }
}

pub fn classify(common: &Path, path: &Path) -> Option<GitKey> {
    let rel = path.strip_prefix(common).ok()?;
    let parts = parts(rel);
    if parts.iter().any(|p| p.ends_with(".lock")) {
        return None;
    }
    match parts.as_slice() {
        ["worktrees"] | ["worktrees", _] | ["worktrees", _, "gitdir"] => Some(GitKey::Relist),
        ["worktrees", name, rest @ ..] => inside(name, rest),
        rest => inside("", rest),
    }
}

pub fn gather<T>(rx: &Receiver<T>, quiet: Duration, max_wait: Duration, mut take: impl FnMut(T)) {
    let end = Instant::now() + max_wait;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        match rx.recv_timeout(quiet.min(left)) {
            Ok(item) => take(item),
            Err(_) => return,
        }
    }
}

fn start_watch(
    path: &Path,
    on: impl Fn(notify::Result<notify::Event>) + Send + 'static,
) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(on).ok()?;
    watcher.watch(path, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

fn reads_only(ev: &notify::Event) -> bool {
    matches!(ev.kind, notify::EventKind::Access(_))
}

pub struct Stopper(Box<dyn Fn() + Send + Sync>);

impl Stopper {
    pub fn stop(&self) {
        (self.0)();
    }
}

pub fn spawn_common(common: PathBuf, sink: impl Fn(GitEvent) -> bool + Send + 'static) -> Stopper {
    let (tx, rx) = std::sync::mpsc::channel::<Option<GitKey>>();
    let stopper = tx.clone();
    std::thread::spawn(move || {
        let root = common.clone();
        let watcher = start_watch(&common, move |res| {
            if let Ok(ev) = res
                && !reads_only(&ev)
            {
                ev.paths.iter().filter_map(|p| classify(&root, p)).for_each(|k| {
                    let _ = tx.send(Some(k));
                });
            }
        });
        let Some(_watcher) = watcher else {
            sink(GitEvent::Failed);
            return;
        };
        while let Ok(Some(first)) = rx.recv() {
            let mut keys = HashSet::from([first]);
            let mut stop = false;
            gather(&rx, QUIET, MAX_WAIT, |k| match k {
                Some(k) => {
                    keys.insert(k);
                }
                None => stop = true,
            });
            if stop || !sink(GitEvent::Keys(keys)) {
                return;
            }
        }
    });
    Stopper(Box::new(move || {
        let _ = stopper.send(None);
    }))
}

enum Note {
    Path(PathBuf),
    Unknown,
    Stop,
}

fn work_path(p: &Path) -> bool {
    !p.components().any(|c| {
        let name = c.as_os_str();
        name == ".git" || SKIPPED_DIRS.iter().any(|d| name == *d)
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn spawn_row(
    root: PathBuf,
    skip: impl Fn(&Path) -> bool + Send + 'static,
    sink: impl Fn(TreeEvent) -> bool + Send + 'static,
) -> Stopper {
    let (tx, rx) = std::sync::mpsc::channel::<Note>();
    let stopper = tx.clone();
    std::thread::spawn(move || {
        let watcher = start_watch(&root, move |res| match res {
            Ok(ev) if reads_only(&ev) => {}
            Ok(ev) if matches!(ev.kind, notify::EventKind::Other) => {
                let _ = tx.send(Note::Unknown);
            }
            Ok(ev) => {
                for p in ev.paths.into_iter().filter(|p| work_path(p) && !skip(p)) {
                    let _ = tx.send(Note::Path(p));
                }
            }
            Err(_) => {
                let _ = tx.send(Note::Unknown);
            }
        });
        let Some(_watcher) = watcher else {
            sink(TreeEvent::Failed);
            return;
        };
        while let Ok(first) = rx.recv() {
            let mut paths: Vec<PathBuf> = Vec::new();
            let mut unknown = false;
            let mut stop = false;
            let mut take = |note: Note| match note {
                Note::Path(p) if paths.len() <= MAX_PATHS => paths.push(p),
                Note::Stop => stop = true,
                _ => unknown = true,
            };
            take(first);
            gather(&rx, QUIET, MAX_WAIT, &mut take);
            if stop {
                return;
            }
            let names = if unknown { None } else { relative_names(&root, paths) };
            let names = names.map(|mut v| {
                v.sort();
                v.dedup();
                v
            });
            if !sink(TreeEvent::Changed { names, at: now_secs() }) {
                return;
            }
        }
    });
    Stopper(Box::new(move || {
        let _ = stopper.send(Note::Stop);
    }))
}
