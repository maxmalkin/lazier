use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::engine::Engine;
use super::tests::Fix;
use super::types::*;
use crate::event::Msg;

#[derive(Default)]
pub struct View {
    pub rows: Vec<RowMeta>,
    pub sums: BTreeMap<RowId, Summary>,
    pub counts: BTreeMap<RowId, usize>,
    pub overlaps: Vec<Overlap>,
    pub base: Option<BaseInfo>,
    pub dones: Vec<Done>,
    pub agent: Vec<RowId>,
    pub activity: Vec<RowId>,
    pub commits: Vec<CommitLine>,
    pub diffs: Vec<DiffReply>,
    pub conflicts: Vec<(String, Option<String>)>,
    pub briefs: Vec<BriefReply>,
    pub quiet_fails: Vec<Option<RowId>>,
}

impl View {
    fn feed(&mut self, msg: SlopMsg) {
        match msg {
            SlopMsg::Rows(rows) => self.rows = rows,
            SlopMsg::Base(b) => self.base = Some(b),
            SlopMsg::Summary(s) => {
                *self.counts.entry(s.id).or_default() += 1;
                self.sums.insert(s.id, *s);
            }
            SlopMsg::Overlap(o) => self.overlaps = o,
            SlopMsg::Activity { id, .. } => self.activity.push(id),
            SlopMsg::Agent(id) => self.agent.push(id),
            SlopMsg::Watch { id, ok } => {
                if !ok {
                    self.quiet_fails.push(id);
                }
            }
            SlopMsg::Commits { commits, .. } => self.commits = commits,
            SlopMsg::Diff(d) => self.diffs.push(*d),
            SlopMsg::Conflict { path, text, .. } => self.conflicts.push((path, text)),
            SlopMsg::Brief(b) => self.briefs.push(*b),
            SlopMsg::Done(d) => self.dones.push(d),
        }
    }

    pub fn pump(&mut self, rx: &Receiver<Msg>, secs: u64, until: impl Fn(&View) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while !until(self) {
            let Some(left) = end.checked_duration_since(Instant::now()) else { return false };
            if let Ok(Msg::Slop(m)) = rx.recv_timeout(left) {
                self.feed(m);
            }
        }
        true
    }

    pub fn drain(&mut self, rx: &Receiver<Msg>, millis: u64) {
        let end = Instant::now() + Duration::from_millis(millis);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            if let Ok(Msg::Slop(m)) = rx.recv_timeout(left) {
                self.feed(m);
            }
        }
    }

    pub fn id_of(&self, path: &std::path::Path) -> RowId {
        self.rows.iter().find(|r| r.path == path).unwrap_or_else(|| panic!("no row {path:?}")).id
    }

    pub fn ask(&mut self, engine: &Engine, rx: &Receiver<Msg>, req: Request) -> Done {
        let op = match &req {
            Request::Land { .. } => Op::Land,
            Request::Rebase { .. } => Op::Rebase,
            Request::RebaseAll { .. } => Op::RebaseAll,
            Request::Remove { .. } => Op::Remove,
            Request::NewWorktree { .. } => Op::NewWorktree,
            Request::TmuxSelect { .. } => Op::TmuxSelect,
            Request::TmuxSend { .. } => Op::TmuxSend,
            _ => Op::Copy,
        };
        let seen = self.dones.len();
        engine.send(req);
        let got = |v: &View| v.dones[seen..].iter().any(|d| d.op == op);
        assert!(self.pump(rx, 30, got), "no result");
        self.dones[seen..].iter().find(|d| d.op == op).cloned().unwrap()
    }
}

pub fn boot(fix: &Fix, base: &str) -> (Engine, Receiver<Msg>, View) {
    fix.age();
    let (tx, rx) = channel();
    let engine = Engine::start(tx, &fix.main, Some(base)).expect("start");
    let mut view = View::default();
    let ok = view.pump(&rx, 30, |v| {
        let live = v.rows.iter().filter(|r| !r.prunable).count();
        live > 0 && v.sums.len() == live
    });
    assert!(ok, "no first summaries: {:?}", view.rows);
    (engine, rx, view)
}
