use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};

use super::rows::{Base, Cache, Hint, Job as RowJob, compute};
use super::rules::{inner_root, nested_roots, short};
use super::types::*;
use crate::event::{Msg, Out};
use crate::git::read::{self, WtFact};
use crate::git::watch::{self, GitEvent, GitKey, Stopper, TreeEvent};

pub(super) struct Row {
    pub meta: RowMeta,
    pub queued: bool,
    pub running: bool,
    pub next: Option<Hint>,
    pub epoch: u64,
    pub cache: Option<Cache>,
    pub live: Arc<AtomicBool>,
    pub stop: Option<Stopper>,
    pub summary: Option<Summary>,
    pub activity: u64,
    pub busy_cmd: bool,
}

#[derive(Default)]
pub(super) struct Recon {
    pub metas: Vec<RowMeta>,
    pub fresh: Vec<RowId>,
    pub changed: Vec<RowId>,
    pub gone: Vec<RowId>,
}

struct Snap {
    meta: RowMeta,
    base: Base,
    nested: Vec<String>,
    hint: Hint,
    epoch: u64,
    cache: Cache,
}

pub(super) enum Job {
    Row(RowId),
    Relist,
    Base,
    Req(Request),
}

pub(super) struct State {
    pub rows: BTreeMap<RowId, Row>,
    pub next_id: RowId,
    pub base: Base,
    pub hi: VecDeque<Job>,
    pub lo: VecDeque<Job>,
    pub overlaps: Vec<Overlap>,
    pub stop: bool,
}

pub(super) struct Shared {
    pub out: Out,
    pub flag: Arc<AtomicBool>,
    pub root: PathBuf,
    pub common: PathBuf,
    pub repo: gix::ThreadSafeRepository,
    pub state: Mutex<State>,
    pub cv: Condvar,
    pub land: Mutex<()>,
    pub roots: RwLock<Vec<PathBuf>>,
    pub common_stop: Mutex<Option<Stopper>>,
}

pub(super) struct Target {
    pub id: RowId,
    pub path: PathBuf,
    pub git_dir: PathBuf,
    pub locked: bool,
    pub branch: Option<String>,
    pub main: bool,
    pub activity: u64,
    pub summary: Summary,
}

pub struct Engine {
    shared: Arc<Shared>,
    info: RepoInfo,
}

fn paths_of(row: &Row) -> BTreeSet<&str> {
    row.summary.iter().flat_map(|s| s.files.iter().map(|f| f.path.as_str())).collect()
}

fn meta_of(id: RowId, fact: &WtFact) -> RowMeta {
    RowMeta {
        id,
        path: fact.path.clone(),
        git_dir: fact.git_dir.clone(),
        name: fact.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        main: fact.main,
        branch: fact.branch.clone(),
        head: fact.head.clone().unwrap_or_default(),
        locked: fact.locked,
        prunable: fact.prunable,
    }
}

impl State {
    pub fn mark(&mut self, id: RowId, hint: Hint) -> bool {
        let Some(row) = self.rows.get_mut(&id).filter(|r| !r.meta.prunable) else { return false };
        row.next = Some(match row.next.take() {
            Some(old) => old.join(hint),
            None => hint,
        });
        if row.running || row.queued {
            return false;
        }
        row.queued = true;
        self.lo.push_back(Job::Row(id));
        true
    }

    pub fn mark_all(&mut self, hint: Hint) {
        let ids: Vec<RowId> = self.rows.keys().copied().collect();
        ids.into_iter().for_each(|id| {
            self.mark(id, hint.clone());
        });
    }

    pub fn recompute_overlap(&mut self, id: RowId) -> bool {
        let before = self.overlaps.clone();
        self.overlaps.retain(|o| o.a != id && o.b != id);
        let Some(mine) = self.rows.get(&id) else { return before != self.overlaps };
        let mine_paths = paths_of(mine);
        let mut fresh = Vec::new();
        for (other, row) in self.rows.iter().filter(|(k, _)| **k != id) {
            let shared: Vec<String> =
                paths_of(row).intersection(&mine_paths).map(|p| p.to_string()).collect();
            if !shared.is_empty() {
                fresh.push(Overlap { a: id.min(*other), b: id.max(*other), paths: shared });
            }
        }
        self.overlaps.extend(fresh);
        self.overlaps.sort_by_key(|o| (o.a, o.b));
        before != self.overlaps
    }

    pub fn reconcile(&mut self, facts: Vec<WtFact>) -> Recon {
        let mut recon = Recon::default();
        let mut keep = BTreeSet::new();
        for fact in facts {
            let found = self.rows.iter().find(|(_, r)| r.meta.path == fact.path).map(|(k, _)| *k);
            let id = found.unwrap_or_else(|| {
                self.next_id += 1;
                self.next_id
            });
            let meta = meta_of(id, &fact);
            match self.rows.get_mut(&id) {
                Some(row) => {
                    if row.meta != meta {
                        recon.changed.push(id);
                    }
                    row.meta = meta.clone();
                }
                None => {
                    recon.fresh.push(id);
                    self.rows.insert(id, new_row(meta.clone()));
                }
            }
            keep.insert(id);
            recon.metas.push(meta);
        }
        recon.gone = self.rows.keys().filter(|k| !keep.contains(k)).copied().collect();
        for id in &recon.gone {
            if let Some(row) = self.rows.remove(id) {
                row.live.store(false, Ordering::Release);
                row.stop.iter().for_each(Stopper::stop);
            }
        }
        recon
    }
}

fn new_row(meta: RowMeta) -> Row {
    Row {
        meta,
        queued: false,
        running: false,
        next: None,
        epoch: 0,
        cache: None,
        live: Arc::new(AtomicBool::new(true)),
        stop: None,
        summary: None,
        activity: 0,
        busy_cmd: false,
    }
}

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn emit(&self, msg: SlopMsg) {
        let _ = self.out.send(Msg::Slop(msg));
    }

    pub fn alive(&self) -> bool {
        self.out.live()
    }

    pub fn push_hi(&self, job: Job) {
        self.lock().hi.push_back(job);
        self.cv.notify_one();
    }

    pub fn push_lo(&self, job: Job) {
        self.lock().lo.push_back(job);
        self.cv.notify_one();
    }

    pub fn mark(&self, id: RowId, hint: Hint) {
        let queued = self.lock().mark(id, hint);
        if queued {
            self.cv.notify_one();
        }
    }

    pub fn mark_all(&self, hint: Hint) {
        self.lock().mark_all(hint);
        self.cv.notify_all();
    }

    pub fn base_info(&self) -> BaseInfo {
        let st = self.lock();
        BaseInfo { name: st.base.name.clone(), id: st.base.id.clone(), short: short(&st.base.id) }
    }

    fn next_job(&self) -> Option<Job> {
        let mut st = self.lock();
        loop {
            if st.stop || !self.alive() {
                return None;
            }
            if let Some(job) = st.hi.pop_front().or_else(|| st.lo.pop_front()) {
                return Some(job);
            }
            st = self.cv.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn id_of_dir(&self, name: &str) -> Option<RowId> {
        let st = self.lock();
        let hit = st.rows.values().find(|r| {
            let dir = r.meta.git_dir.file_name().and_then(|n| n.to_str());
            if name.is_empty() { r.meta.main } else { !r.meta.main && dir == Some(name) }
        });
        hit.map(|r| r.meta.id)
    }

    fn git_event(&self, ev: GitEvent) -> bool {
        if !self.alive() {
            return false;
        }
        match ev {
            GitEvent::Failed => self.emit(SlopMsg::Watch { id: None, ok: false }),
            GitEvent::Keys(keys) => self.git_keys(keys.into_iter().collect()),
        }
        true
    }

    fn git_keys(&self, keys: Vec<GitKey>) {
        let (mut relist, mut base) = (false, false);
        for key in keys {
            match key {
                GitKey::Row(name) => {
                    self.id_of_dir(&name).into_iter().for_each(|id| self.mark(id, Hint::Full))
                }
                GitKey::Agent(name) => {
                    self.id_of_dir(&name).into_iter().for_each(|id| self.emit(SlopMsg::Agent(id)))
                }
                GitKey::Branch(name) => {
                    base = true;
                    self.mark_branch(&name);
                }
                GitKey::Refs => base = true,
                GitKey::Relist => relist = true,
            }
        }
        if relist {
            self.push_lo(Job::Relist);
        }
        if base {
            self.push_lo(Job::Base);
        }
    }

    fn mark_branch(&self, name: &str) {
        let ids: Vec<RowId> = {
            let st = self.lock();
            let named = |r: &&Row| {
                r.summary.as_ref().map_or(r.meta.branch.as_deref(), |s| s.branch.as_deref())
                    == Some(name)
            };
            st.rows.values().filter(named).map(|r| r.meta.id).collect()
        };
        ids.into_iter().for_each(|id| self.mark(id, Hint::Full));
    }

    fn tree_event(&self, id: RowId, live: &AtomicBool, ev: TreeEvent) -> bool {
        if !self.alive() || !live.load(Ordering::Acquire) {
            return false;
        }
        match ev {
            TreeEvent::Failed => self.emit(SlopMsg::Watch { id: Some(id), ok: false }),
            TreeEvent::Changed { names, at } => {
                if let Some(row) = self.lock().rows.get_mut(&id) {
                    row.activity = at;
                }
                self.emit(SlopMsg::Activity { id, at });
                self.mark(id, names.map_or(Hint::Full, Hint::Paths));
            }
        }
        true
    }

    fn watch_row(self: &Arc<Self>, id: RowId, path: PathBuf, live: Arc<AtomicBool>) -> Stopper {
        let (skip_shared, sink_shared) = (self.clone(), self.clone());
        let own = path.clone();
        let skip = move |p: &Path| {
            let roots = skip_shared.roots.read().unwrap_or_else(|e| e.into_inner());
            inner_root(&own, &roots, p)
        };
        watch::spawn_row(path, skip, move |ev| sink_shared.tree_event(id, &live, ev))
    }

    fn relist(self: &Arc<Self>, repo: &gix::Repository) {
        let facts = read::worktree_facts(repo);
        let all: Vec<PathBuf> = facts.iter().map(|f| f.path.clone()).collect();
        *self.roots.write().unwrap_or_else(|e| e.into_inner()) = all;
        let (recon, moved) = {
            let mut st = self.lock();
            let recon = st.reconcile(facts);
            let before = st.overlaps.len();
            st.overlaps.retain(|o| !recon.gone.contains(&o.a) && !recon.gone.contains(&o.b));
            let moved = before != st.overlaps.len();
            (recon, moved)
        };
        self.emit(SlopMsg::Rows(recon.metas.clone()));
        if moved {
            let overlaps = self.lock().overlaps.clone();
            self.emit(SlopMsg::Overlap(overlaps));
        }
        for meta in recon.metas.iter().filter(|m| recon.fresh.contains(&m.id)) {
            self.emit(SlopMsg::Agent(meta.id));
            self.start_row(meta);
        }
        recon.changed.into_iter().for_each(|id| self.mark(id, Hint::Full));
    }

    fn start_row(self: &Arc<Self>, meta: &RowMeta) {
        if meta.prunable {
            return;
        }
        let live = self.lock().rows.get(&meta.id).map(|r| r.live.clone());
        if let Some(live) = live.filter(|_| self.alive()) {
            let stopper = self.watch_row(meta.id, meta.path.clone(), live);
            match self.lock().rows.get_mut(&meta.id) {
                Some(row) if self.alive() => row.stop = Some(stopper),
                _ => stopper.stop(),
            }
        }
        self.mark(meta.id, Hint::Full);
    }

    fn base_job(&self, repo: &gix::Repository) {
        let name = self.lock().base.name.clone();
        let Some(id) = read::ref_id(repo, &name) else { return };
        let changed = {
            let mut st = self.lock();
            let moved = st.base.id != id;
            if moved {
                st.base.id = id;
                st.rows.values_mut().for_each(|r| r.epoch += 1);
                st.mark_all(Hint::Full);
            }
            moved
        };
        if changed {
            self.emit(SlopMsg::Base(self.base_info()));
            self.cv.notify_all();
        }
    }

    fn row_input(&self, id: RowId) -> Option<Snap> {
        let mut st = self.lock();
        let base = st.base.clone();
        let row = st.rows.get_mut(&id)?;
        row.queued = false;
        row.running = true;
        let hint = row.next.take().unwrap_or(Hint::Full);
        let roots = self.roots.read().unwrap_or_else(|e| e.into_inner());
        let nested = nested_roots(&row.meta.path, &roots);
        let cache = row.cache.take().unwrap_or_default();
        Some(Snap { meta: row.meta.clone(), base, nested, hint, epoch: row.epoch, cache })
    }

    fn row_done(&self, id: RowId, epoch: u64, cache: Cache, summary: Option<Summary>) {
        let mut msgs = Vec::new();
        {
            let mut st = self.lock();
            let Some(row) = st.rows.get_mut(&id) else { return };
            row.running = false;
            row.cache = Some(cache);
            let fresh = summary.filter(|_| row.epoch == epoch);
            let again = row.next.is_some() && !row.queued;
            row.queued |= again;
            if let Some(s) = fresh.filter(|s| row.summary.as_ref() != Some(s)) {
                row.summary = Some(s.clone());
                msgs.push(SlopMsg::Summary(Box::new(s)));
                if st.recompute_overlap(id) {
                    msgs.push(SlopMsg::Overlap(st.overlaps.clone()));
                }
            }
            if again {
                st.lo.push_back(Job::Row(id));
            }
        }
        msgs.into_iter().for_each(|m| self.emit(m));
        self.cv.notify_one();
    }

    fn row_job(&self, repo: &gix::Repository, id: RowId) {
        let Some(Snap { meta, base, nested, hint, epoch, mut cache }) = self.row_input(id) else {
            return;
        };
        let job = RowJob { repo, meta: &meta, base: &base, nested: &nested, hint };
        let run =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compute(job, &mut cache)));
        self.row_done(id, epoch, cache, run.ok());
    }

    fn run(self: &Arc<Self>, repo: &gix::Repository, job: Job) {
        match job {
            Job::Row(id) => self.row_job(repo, id),
            Job::Relist => self.relist(repo),
            Job::Base => self.base_job(repo),
            Job::Req(req) => self.request(repo, req),
        }
    }
}

fn worker(shared: Arc<Shared>) {
    let mut repo = shared.repo.to_thread_local();
    repo.object_cache_size(Some(8 * 1024 * 1024));
    while let Some(job) = shared.next_job() {
        let step = std::panic::AssertUnwindSafe(|| shared.run(&repo, job));
        let _ = std::panic::catch_unwind(step);
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 4)
}

impl Engine {
    pub fn start(tx: Sender<Msg>, path: &Path, base: Option<&str>) -> anyhow::Result<Engine> {
        let found = gix::ThreadSafeRepository::discover(path)?;
        let main = read::main_repo(&found.to_thread_local());
        let root =
            main.workdir().ok_or_else(|| anyhow::anyhow!("a bare repository has no work tree"))?;
        let root = root.canonicalize()?;
        let common = main.common_dir().canonicalize()?;
        let name = base
            .map(str::to_string)
            .or_else(|| read::default_base(&main))
            .ok_or_else(|| anyhow::anyhow!("no base branch found, name one with --base"))?;
        let id = read::ref_id(&main, &name)
            .ok_or_else(|| anyhow::anyhow!("the base branch {name} does not exist"))?;
        let info = RepoInfo {
            root: root.clone(),
            git_dir: common.clone(),
            name: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            base: BaseInfo { name: name.clone(), short: short(&id), id: id.clone() },
        };
        let alive = Arc::new(AtomicBool::new(true));
        let state = State {
            rows: BTreeMap::new(),
            next_id: 0,
            base: Base { name, id },
            hi: VecDeque::new(),
            lo: VecDeque::from([Job::Relist]),
            overlaps: Vec::new(),
            stop: false,
        };
        let shared = Arc::new(Shared {
            out: Out::new(tx, alive.clone()),
            flag: alive,
            root,
            common: common.clone(),
            repo: main.into_sync(),
            state: Mutex::new(state),
            cv: Condvar::new(),
            land: Mutex::new(()),
            roots: RwLock::new(Vec::new()),
            common_stop: Mutex::new(None),
        });
        for _ in 0..threads() {
            let shared = shared.clone();
            std::thread::spawn(move || worker(shared));
        }
        let sink = shared.clone();
        let stopper = watch::spawn_common(common, move |ev| sink.git_event(ev));
        *shared.common_stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stopper);
        Ok(Engine { shared, info })
    }

    #[cfg(test)]
    pub(super) fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub fn info(&self) -> &RepoInfo {
        &self.info
    }

    pub fn send(&self, req: Request) {
        match req {
            Request::Refresh(id) => self.shared.mark(id, Hint::Full),
            Request::RefreshAll => {
                self.shared.mark_all(Hint::Full);
                self.shared.push_lo(Job::Relist);
                self.shared.push_lo(Job::Base);
            }
            other => self.shared.push_hi(Job::Req(other)),
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.flag.store(false, Ordering::Release);
        let mut st = self.shared.lock();
        st.stop = true;
        st.rows.values().filter_map(|r| r.stop.as_ref()).for_each(Stopper::stop);
        drop(st);
        let common = self.shared.common_stop.lock().unwrap_or_else(|e| e.into_inner());
        common.iter().for_each(Stopper::stop);
        self.shared.cv.notify_all();
    }
}

pub fn agent_file(meta: &RowMeta) -> PathBuf {
    meta.git_dir.join("lazier").join("agent.jsonl")
}
