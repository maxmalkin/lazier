use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::agent_log::{AgentLog, Kind};
use super::cache::Cache;
use super::grid::Grid;
use super::lines::{conflict_lines, parse_diff};
use super::time::{SEEN_SECS, STUCK_SECS};
use crate::agent::{self, Event};
use crate::event::Msg;
use crate::git::slop::{
    BaseInfo, BriefReply, CommitLine, DiffReply, Done, Merge, Op, Overlap, Request, RowId, RowMeta,
    SlopMsg, Summary, agent_file,
};

pub const TICKS_KEEP: usize = 2000;
pub const TICK_WINDOW: u64 = 600;

#[derive(Debug)]
pub struct AgentRead {
    pub id: RowId,
    pub epoch: u64,
    pub from: u64,
    pub events: Vec<Event>,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Board,
    Focus(RowId),
    Grid,
    Land,
    Agents,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Land(RowId),
    Remove(RowId, bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Overlay {
    None,
    Help(usize),
    Confirm { text: String, then: Then, armed: bool },
    Input { prompt: String, buf: String },
    Error { cmd: String, lines: Vec<String> },
}

#[derive(Debug)]
pub enum Out {
    Req(Request),
    Read { id: RowId, epoch: u64, path: PathBuf, offset: u64 },
    Full(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BriefUse {
    Copy,
    Send,
}

pub struct Row {
    pub meta: RowMeta,
    pub tag: char,
    pub summary: Option<Summary>,
    pub rev: u64,
    pub log: AgentLog,
    pub activity: u64,
    pub ticks: VecDeque<u64>,
    pub no_watch: bool,
}

impl Row {
    pub fn new(meta: RowMeta) -> Row {
        Row {
            meta,
            tag: '*',
            summary: None,
            rev: 0,
            log: AgentLog::default(),
            activity: 0,
            ticks: VecDeque::new(),
            no_watch: false,
        }
    }

    pub fn id(&self) -> RowId {
        self.meta.id
    }

    pub fn branch(&self) -> Option<String> {
        match &self.summary {
            Some(s) if !self.meta.prunable => s.branch.clone(),
            _ => self.meta.branch.clone(),
        }
    }

    pub fn head_id(&self) -> String {
        match &self.summary {
            Some(s) if !self.meta.prunable && !s.head.is_empty() => s.head.clone(),
            _ => self.meta.head.clone(),
        }
    }

    pub fn name(&self) -> String {
        self.branch().unwrap_or_else(|| self.meta.name.clone())
    }

    pub fn file_change(&self) -> u64 {
        let last = self.summary.as_ref().map_or(0, |s| s.last_change);
        self.activity.max(last)
    }

    pub fn last_t(&self) -> u64 {
        self.log.last_t.max(self.file_change())
    }

    pub fn kind(&self, now: u64) -> Kind {
        if let Some(state) = self.log.state() {
            let stuck = state == crate::agent::State::Working && self.stuck_edge() <= now;
            return if stuck { Kind::Idle } else { Kind::of(state) };
        }
        let seen = self.file_change();
        if seen > 0 && now.saturating_sub(seen) < SEEN_SECS { Kind::Working } else { Kind::Idle }
    }

    fn stuck_edge(&self) -> u64 {
        self.last_t() + STUCK_SECS
    }

    pub fn next_edge(&self, now: u64) -> Option<u64> {
        if self.log.state() == Some(crate::agent::State::Working) {
            return Some(self.stuck_edge()).filter(|at| *at > now);
        }
        let seen = self.file_change();
        let seen_only = self.log.state().is_none() && seen > 0;
        (seen_only && now.saturating_sub(seen) < SEEN_SECS).then_some(seen + SEEN_SECS)
    }

    pub fn source(&self) -> &str {
        match (self.log.state(), &self.log.by) {
            (Some(_), Some(by)) => by,
            _ => "seen",
        }
    }

    pub fn agent_name(&self) -> String {
        self.log.agent.clone().unwrap_or_else(|| "?".to_string())
    }

    pub fn shows_agent(&self) -> bool {
        !self.meta.main || self.log.last_t > 0
    }

    pub fn ahead(&self) -> u32 {
        self.summary.as_ref().map_or(0, |s| s.ahead)
    }

    pub fn merge(&self) -> Option<&Merge> {
        self.summary.as_ref().map(|s| &s.merge)
    }

    pub fn conflicts(&self) -> &[String] {
        match self.merge() {
            Some(Merge::Conflict(paths)) => paths,
            _ => &[],
        }
    }

    pub fn push_tick(&mut self, t: u64) {
        if self.ticks.back().is_none_or(|last| *last < t) {
            self.ticks.push_back(t);
        }
        while self.ticks.len() > TICKS_KEEP {
            self.ticks.pop_front();
        }
    }

    pub fn trim_ticks(&mut self, now: u64) {
        while self.ticks.front().is_some_and(|t| now.saturating_sub(*t) > TICK_WINDOW) {
            self.ticks.pop_front();
        }
    }
}

pub struct DiffView {
    pub vs_base: Vec<Line<'static>>,
    pub split: Vec<Line<'static>>,
}

pub type DiffKey = (RowId, String, bool);

pub type SettingsFn = Box<dyn Fn(&str) -> Option<PathBuf>>;

pub struct Env {
    pub settings: SettingsFn,
    pub command: Box<dyn Fn(&str) -> String>,
    pub in_tmux: bool,
}

impl Env {
    pub fn real() -> Env {
        Env {
            settings: Box::new(crate::install::real_settings_path),
            command: Box::new(crate::install::hook_command),
            in_tmux: std::env::var_os("TMUX").is_some_and(|v| !v.is_empty()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HookState {
    Installed,
    Missing(usize),
    Unknown(String),
    NoPath,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HookStatus {
    pub agent: &'static str,
    pub path: Option<PathBuf>,
    pub state: HookState,
}

pub struct Model {
    pub root: PathBuf,
    pub base: BaseInfo,
    pub rows: Vec<Row>,
    pub order: Vec<usize>,
    pub overlaps: Vec<Overlap>,
    pub now: u64,
    pub area: Rect,
    pub screen: Screen,
    pub overlay: Overlay,
    pub selected: RowId,
    pub pinned: bool,
    pub focus: u8,
    pub lower: u8,
    pub file: Option<String>,
    pub scroll: [usize; 8],
    pub grid: Grid,
    pub land_queue: Vec<RowId>,
    pub land_cur: usize,
    pub agents_cur: usize,
    pub hooks_cur: usize,
    pub message: Option<(bool, String)>,
    pub out: Vec<Out>,
    pub bell: bool,
    pub quit: bool,
    pub epoch: u64,
    pub reread: bool,
    pub seq: u64,
    pub no_git_watch: bool,
    pub diff: Cache<DiffKey, DiffView>,
    pub conflict: Cache<(RowId, String), Option<Vec<Line<'static>>>>,
    pub brief: Cache<RowId, BriefReply>,
    pub commits: Cache<(RowId, String), Vec<CommitLine>>,
    pub brief_use: Option<(RowId, BriefUse)>,
    pub hooks: Vec<HookStatus>,
    pub env: Env,
    pub held: VecDeque<Done>,
    pub running: usize,
    pub running_all: usize,
}

pub fn assign_tag(name: &str, used: &HashSet<char>) -> char {
    let own = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase);
    let all = ('A'..='Z').chain('0'..='9');
    own.chain(all).find(|c| !used.contains(c)).unwrap_or('*')
}

fn last_piece(line: &str) -> String {
    line.rsplit('\r').find(|p| !p.is_empty()).unwrap_or("").to_string()
}

fn land_rank(kind: Kind) -> u8 {
    match kind {
        Kind::Done => 0,
        Kind::Idle | Kind::Exited => 1,
        Kind::Waiting => 2,
        Kind::Error => 3,
        Kind::Working => 4,
    }
}

impl Model {
    pub fn new(root: PathBuf, base: BaseInfo, env: Env) -> Model {
        Model {
            root,
            base,
            rows: Vec::new(),
            order: Vec::new(),
            overlaps: Vec::new(),
            now: agent::unix_now(),
            area: Rect::new(0, 0, 80, 24),
            screen: Screen::Board,
            overlay: Overlay::None,
            selected: 0,
            pinned: false,
            focus: 1,
            lower: 5,
            file: None,
            scroll: [0; 8],
            grid: Grid::default(),
            land_queue: Vec::new(),
            land_cur: 0,
            agents_cur: 0,
            hooks_cur: 0,
            message: None,
            out: Vec::new(),
            bell: false,
            quit: false,
            epoch: 0,
            reread: false,
            seq: 0,
            no_git_watch: false,
            diff: Cache::default(),
            conflict: Cache::default(),
            brief: Cache::default(),
            commits: Cache::default(),
            brief_use: None,
            hooks: Vec::new(),
            env,
            held: VecDeque::new(),
            running: 0,
            running_all: 0,
        }
    }

    pub fn row(&self, id: RowId) -> Option<&Row> {
        self.rows.iter().find(|r| r.id() == id)
    }

    pub fn row_mut(&mut self, id: RowId) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id() == id)
    }

    pub fn sorted(&self) -> impl Iterator<Item = &Row> {
        self.order.iter().filter_map(|i| self.rows.get(*i))
    }

    pub fn cursor(&self) -> usize {
        self.sorted().position(|r| r.id() == self.selected).unwrap_or(0)
    }

    pub fn current(&self) -> Option<RowId> {
        match self.screen {
            Screen::Board => self.row(self.selected).map(Row::id),
            Screen::Focus(id) => self.row(id).map(Row::id),
            Screen::Grid => self.grid_current(),
            Screen::Land => self.queue().get(self.land_cur).copied(),
            Screen::Agents => self.sorted().nth(self.agents_cur).map(Row::id),
        }
    }

    pub fn resort(&mut self) {
        let now = self.now;
        let mut idx: Vec<usize> = (0..self.rows.len()).collect();
        idx.sort_by_key(|i| {
            let r = &self.rows[*i];
            (r.kind(now), std::cmp::Reverse(r.last_t()), r.id())
        });
        self.order = idx;
        if !self.pinned || self.row(self.selected).is_none() {
            self.selected = self.order.first().map_or(0, |i| self.rows[*i].id());
        }
        self.agents_cur = self.agents_cur.min(self.rows.len().saturating_sub(1));
    }

    pub fn tick(&mut self, now: u64) {
        self.now = now;
        for r in &mut self.rows {
            r.trim_ticks(now);
        }
        self.resort();
    }

    pub fn push(&mut self, req: Request) {
        match req {
            Request::Land { .. } | Request::Remove { .. } | Request::Rebase { .. } => {
                self.running += 1;
            }
            Request::RebaseAll { .. } => self.running_all += 1,
            _ => {}
        }
        self.out.push(Out::Req(req));
    }

    pub fn say(&mut self, ok: bool, text: impl Into<String>) {
        self.message = Some((ok, text.into()));
    }

    pub fn update(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Key(key) if key.kind == ratatui::crossterm::event::KeyEventKind::Press => {
                self.on_key(key)
            }
            Msg::Key(_) => return false,
            Msg::Mouse(m) if !self.on_mouse(m) => return false,
            Msg::Mouse(_) => {}
            Msg::Resize => {}
            Msg::Slop(m) => self.on_slop(m),
            Msg::SlopAgent(r) => self.on_agent_read(r),
            _ => return false,
        }
        self.resort();
        self.sync();
        self.release();
        true
    }

    fn on_slop(&mut self, msg: SlopMsg) {
        match msg {
            SlopMsg::Rows(metas) => self.apply_rows(metas),
            SlopMsg::Base(b) => self.base = b,
            SlopMsg::Summary(s) => self.apply_summary(*s),
            SlopMsg::Overlap(mut v) => {
                v.sort_by_key(|o| (o.a, o.b));
                self.overlaps = v;
            }
            SlopMsg::Activity { id, at } => self.apply_activity(id, at),
            SlopMsg::Agent(id) => self.want_read(id),
            SlopMsg::Watch { id, ok } => self.apply_watch(id, ok),
            SlopMsg::Commits { id, commits } => self.apply_commits(id, commits),
            SlopMsg::Diff(r) => self.apply_diff(*r),
            SlopMsg::Conflict { seq, text } => self.apply_conflict(seq, text),
            SlopMsg::Brief(b) => self.apply_brief(*b),
            SlopMsg::Done(d) => self.on_done(d),
        }
    }

    fn apply_summary(&mut self, s: Summary) {
        if let Some(r) = self.row_mut(s.id) {
            r.rev += 1;
            r.summary = Some(s);
        }
    }

    fn apply_commits(&mut self, id: RowId, commits: Vec<CommitLine>) {
        if let Some(key) = self.commits_key(id) {
            self.commits.fill_key(&key, commits);
        }
    }

    fn apply_activity(&mut self, id: RowId, at: u64) {
        if let Some(r) = self.row_mut(id) {
            r.activity = r.activity.max(at);
            r.push_tick(at);
        }
    }

    fn apply_watch(&mut self, id: Option<RowId>, ok: bool) {
        match id {
            Some(id) => {
                if let Some(r) = self.row_mut(id) {
                    r.no_watch = !ok;
                }
            }
            None => self.no_git_watch = !ok,
        }
    }

    fn apply_diff(&mut self, r: DiffReply) {
        let split = self.split_lines(&r);
        let view = DiffView { vs_base: parse_diff(&r.vs_base), split };
        if self.diff.asking(r.seq).is_some() {
            self.diff.fill(r.seq, view);
        } else {
            self.grid.fill(r.seq, view);
        }
    }

    fn split_lines(&self, r: &DiffReply) -> Vec<Line<'static>> {
        let head = |t: String| {
            Line::from(Span::styled(
                t,
                Style::new().fg(Color::DarkGray).add_modifier(Modifier::BOLD),
            ))
        };
        let (name, short) = self.row(r.id).map_or((String::new(), String::new()), |row| {
            let id = row.summary.as_ref().map_or("", |s| s.head.as_str());
            (row.name(), id.chars().take(7).collect())
        });
        let mut out = Vec::new();
        if !r.committed.is_empty() {
            out.push(head(format!("── committed on {name} ({short}) ──")));
            out.extend(parse_diff(&r.committed));
            out.push(Line::default());
        }
        if !r.work.is_empty() {
            out.push(head("── work tree, not committed ──".to_string()));
            out.extend(parse_diff(&r.work));
        }
        if out.is_empty() && !r.vs_base.is_empty() {
            out.push(Line::from(Span::styled(
                "no diff for this file",
                Style::new().fg(Color::DarkGray),
            )));
        }
        out
    }

    fn apply_conflict(&mut self, seq: u64, text: Option<String>) {
        let theirs = self
            .conflict
            .asking(seq)
            .and_then(|(id, _)| self.row(*id))
            .map(Row::name)
            .unwrap_or_default();
        let ours = self.base.name.clone();
        self.conflict.fill(seq, text.map(|t| conflict_lines(&t, &ours, &theirs)));
    }

    fn apply_brief(&mut self, b: BriefReply) {
        let id = b.id;
        if !self.brief.fill_key(&id, b) {
            return;
        }
        if let Some((_, use_)) = self.brief_use.take_if(|(w, _)| *w == id) {
            self.use_brief(id, use_);
        }
    }

    pub fn apply_rows(&mut self, metas: Vec<RowMeta>) {
        let mut old = std::mem::take(&mut self.rows);
        let mut remap: HashMap<RowId, RowId> = HashMap::new();
        let mut rows = Vec::new();
        for meta in metas {
            let row = match old.iter().position(|r| r.meta.path == meta.path) {
                Some(i) => {
                    let mut r = old.swap_remove(i);
                    remap.insert(r.id(), meta.id);
                    r.meta = meta;
                    r
                }
                None => Row::new(meta),
            };
            rows.push(row);
        }
        assign_tags(&mut rows);
        self.rows = rows;
        self.remap_ids(&remap);
        self.after_rows();
    }

    fn after_rows(&mut self) {
        let reread = std::mem::take(&mut self.reread);
        if reread {
            self.clear_caches();
        }
        let ids: Vec<RowId> = self
            .rows
            .iter()
            .filter(|r| (reread || !r.log.loaded) && !r.meta.prunable)
            .map(Row::id)
            .collect();
        for id in ids {
            self.want_read(id);
        }
        self.resort();
        self.grid_rows_changed();
    }

    fn remap_ids(&mut self, remap: &HashMap<RowId, RowId>) {
        let same = remap.iter().all(|(a, b)| a == b);
        let map = |id: RowId| remap.get(&id).copied();
        self.selected = map(self.selected).unwrap_or(self.selected);
        if let Screen::Focus(id) = self.screen {
            self.screen = map(id).map_or(Screen::Board, Screen::Focus);
        }
        self.land_queue = self.land_queue.iter().filter_map(|id| map(*id)).collect();
        self.grid.remap(map);
        self.overlaps.retain(|o| remap.contains_key(&o.a) && remap.contains_key(&o.b));
        for o in &mut self.overlaps {
            (o.a, o.b) = (map(o.a).unwrap_or(o.a), map(o.b).unwrap_or(o.b));
        }
        if !same {
            self.clear_caches();
        }
    }

    pub fn clear_caches(&mut self) {
        self.diff.clear();
        self.grid.clear_diffs();
        self.conflict.clear();
        self.brief.clear();
        self.commits.clear();
        self.brief_use = None;
    }

    pub fn engine_restarted(&mut self) {
        self.epoch += 1;
        self.reread = true;
        self.running = 0;
        self.running_all = 0;
        self.overlaps.clear();
        self.out.retain(|o| !matches!(o, Out::Read { .. }));
        for r in &mut self.rows {
            r.log.inflight = false;
            r.log.again = false;
        }
        self.clear_caches();
    }

    pub fn want_read(&mut self, id: RowId) {
        let epoch = self.epoch;
        let Some(r) = self.row_mut(id) else { return };
        if r.log.inflight {
            r.log.again = true;
            return;
        }
        r.log.inflight = true;
        let (path, offset) = (agent_file(&r.meta), r.log.offset);
        self.out.push(Out::Read { id, epoch, path, offset });
    }

    fn on_agent_read(&mut self, r: AgentRead) {
        if r.epoch != self.epoch {
            return;
        }
        let Some(row) = self.row_mut(r.id) else { return };
        row.log.inflight = false;
        if r.from == row.log.offset {
            row.log.offset = r.offset;
            self.take_events(r.id, r.events);
        }
        let again = self.row_mut(r.id).is_some_and(|row| std::mem::take(&mut row.log.again));
        if again {
            self.want_read(r.id);
        }
    }

    pub fn take_events(&mut self, id: RowId, events: Vec<Event>) {
        let now = self.now;
        let Some(row) = self.row_mut(id) else { return };
        let before = row.kind(now);
        let loaded = row.log.loaded;
        let times: Vec<u64> = events.iter().map(|e| e.t).collect();
        row.log.apply(events);
        times.into_iter().for_each(|t| row.push_tick(t));
        row.log.loaded = true;
        let after = row.kind(now);
        if loaded && after != before && matches!(after, Kind::Waiting | Kind::Error) {
            self.bell = true;
        }
    }

    pub fn fresh(&mut self, id: RowId) {
        let Some(row) = self.row(id) else { return };
        let (path, offset) = (agent_file(&row.meta), row.log.offset);
        let (events, next) = agent::read_new(&path, offset);
        if events.is_empty() && next == offset {
            return;
        }
        if let Some(row) = self.row_mut(id) {
            row.log.offset = next;
        }
        self.take_events(id, events);
    }

    pub fn busy(&mut self, id: RowId) -> bool {
        self.fresh(id);
        self.row(id).is_some_and(|r| r.kind(self.now).busy())
    }

    pub fn busy_ids(&mut self) -> Vec<RowId> {
        let ids: Vec<RowId> = self.rows.iter().map(Row::id).collect();
        ids.into_iter().filter(|id| self.busy(*id)).collect()
    }

    fn commits_key(&self, id: RowId) -> Option<(RowId, String)> {
        self.row(id).and_then(|r| r.summary.as_ref()).map(|s| (id, s.head.clone()))
    }

    pub fn commits_of(&self, id: RowId) -> Option<&Vec<CommitLine>> {
        self.commits_key(id).and_then(|k| self.commits.get(&k))
    }

    pub fn picked_file(&self, id: RowId) -> Option<String> {
        let files = &self.row(id)?.summary.as_ref()?.files;
        let by_path = self.file.as_ref().filter(|p| files.iter().any(|f| &f.path == *p));
        by_path.or_else(|| files.first().map(|f| &f.path)).cloned()
    }

    pub fn file_index(&self, id: RowId) -> usize {
        let Some(path) = self.picked_file(id) else { return 0 };
        let files = self.row(id).and_then(|r| r.summary.as_ref()).map(|s| &s.files);
        files.and_then(|fs| fs.iter().position(|f| f.path == path)).unwrap_or(0)
    }

    pub fn sync(&mut self) {
        if self.screen == Screen::Grid {
            return self.sync_grid();
        }
        let Some(id) = self.current() else { return };
        let Some(row) = self.row(id) else { return };
        let rev = row.rev;
        let head = row.summary.as_ref().map(|s| s.head.clone());
        let conflict = row.conflicts().first().cloned();
        match self.screen {
            Screen::Board | Screen::Focus(_) => {
                let split = matches!(self.screen, Screen::Focus(_));
                self.sync_commits(id, rev, head);
                self.sync_diff(id, rev, split);
            }
            Screen::Land => {
                self.sync_conflict(id, rev, conflict);
                self.sync_brief(id, rev);
            }
            Screen::Agents | Screen::Grid => {}
        }
    }

    fn sync_commits(&mut self, id: RowId, rev: u64, head: Option<String>) {
        let Some(head) = head else { return };
        if self.commits.need(&(id, head), rev, &mut self.seq).is_some() {
            self.push(Request::Commits(id));
        }
    }

    fn sync_diff(&mut self, id: RowId, rev: u64, split: bool) {
        let Some(path) = self.picked_file(id) else { return };
        let key = (id, path.clone(), split);
        if let Some(seq) = self.diff.need(&key, rev, &mut self.seq) {
            self.push(Request::Diff { id, path, seq, split });
        }
    }

    fn sync_conflict(&mut self, id: RowId, rev: u64, path: Option<String>) {
        let Some(path) = path else { return };
        if let Some(seq) = self.conflict.need(&(id, path.clone()), rev, &mut self.seq) {
            self.push(Request::Conflict { id, path, seq });
        }
    }

    fn sync_brief(&mut self, id: RowId, rev: u64) {
        if self.brief.need(&id, rev, &mut self.seq).is_some() {
            self.push(Request::Brief(id));
        }
    }

    pub fn want_brief(&mut self, id: RowId, use_: BriefUse) {
        self.brief.clear();
        self.brief_use = Some((id, use_));
        let rev = self.row(id).map_or(0, |r| r.rev);
        self.sync_brief(id, rev);
    }

    pub fn arm(&mut self) {
        if let Overlay::Confirm { armed, .. } = &mut self.overlay {
            *armed = true;
        }
    }

    pub fn release(&mut self) {
        while matches!(self.overlay, Overlay::None)
            && let Some(d) = self.held.pop_front()
        {
            self.show_done(d);
        }
    }

    pub fn action_runs(&self) -> bool {
        self.running + self.running_all > 0
    }

    fn count_done(&mut self, op: Op) {
        match op {
            Op::Land | Op::Remove => self.running = self.running.saturating_sub(1),
            Op::Rebase if self.running_all == 0 => self.running = self.running.saturating_sub(1),
            Op::RebaseAll => self.running_all = self.running_all.saturating_sub(1),
            _ => {}
        }
    }

    fn on_done(&mut self, d: Done) {
        self.count_done(d.op);
        self.held.push_back(d);
        self.release();
    }

    fn show_done(&mut self, d: Done) {
        let output: Vec<String> = d.output.iter().map(|l| last_piece(l)).collect();
        if d.op == Op::Remove && d.can_force && d.id.is_some() {
            let why: Vec<&str> = output.iter().map(String::as_str).collect();
            let text = format!("{}\nRemove it anyway and drop the branch?", why.join(" · "));
            let then = Then::Remove(d.id.unwrap_or(0), true);
            self.overlay = Overlay::Confirm { text, then, armed: false };
            return;
        }
        let shown: Vec<&String> = output.iter().filter(|l| !l.trim().is_empty()).collect();
        let default = if d.ok { "done" } else { "failed" };
        self.say(d.ok, shown.first().map_or(default, |l| l.as_str()));
        if !d.ok && !d.refused && shown.len() > 1 {
            let cmd = format!("{:?}", d.op).to_lowercase();
            self.overlay = Overlay::Error { cmd, lines: output };
        }
    }

    pub fn use_brief(&mut self, id: RowId, use_: BriefUse) {
        let Some(text) = self.brief_text(id) else { return };
        match use_ {
            BriefUse::Copy => {
                self.push(Request::Copy(text));
                self.say(true, "brief copied");
            }
            BriefUse::Send => self.send_text(id, text),
        }
    }

    fn send_text(&mut self, id: RowId, text: String) {
        match self.pane_of(id) {
            Some(pane) => {
                self.push(Request::TmuxSend { pane, text });
                self.say(true, "brief sent");
            }
            None => self.say(false, "no tmux pane is known for this row"),
        }
    }

    pub fn brief_text(&self, id: RowId) -> Option<String> {
        self.brief.get(&id).map(super::brief::text)
    }

    pub fn pane_of(&self, id: RowId) -> Option<String> {
        self.row(id).and_then(|r| r.log.pane.clone())
    }

    pub fn can_tmux(&self, id: RowId) -> bool {
        self.env.in_tmux && self.pane_of(id).is_some()
    }

    pub fn queue(&self) -> Vec<RowId> {
        let eligible = |r: &&Row| !r.meta.main && r.ahead() > 0 && !r.meta.prunable;
        let ids: HashSet<RowId> = self.rows.iter().filter(eligible).map(Row::id).collect();
        let mut q: Vec<RowId> =
            self.land_queue.iter().copied().filter(|i| ids.contains(i)).collect();
        let mut rest: Vec<&Row> = self.rows.iter().filter(eligible).collect();
        let now = self.now;
        rest.sort_by_key(|r| (land_rank(r.kind(now)), r.id()));
        let fresh: Vec<RowId> = rest.iter().map(|r| r.id()).filter(|i| !q.contains(i)).collect();
        q.extend(fresh);
        q
    }

    pub fn not_queued(&self) -> Vec<&Row> {
        let base = &self.base.name;
        let skip = |r: &&Row| {
            r.meta.main
                || r.meta.prunable
                || r.summary.is_none()
                || r.ahead() > 0
                || r.branch().as_deref() == Some(base.as_str())
        };
        self.sorted().filter(|r| !skip(r)).collect()
    }

    pub fn path_of(&self, id: RowId) -> Option<&Path> {
        self.row(id).map(|r| r.meta.path.as_path())
    }
}

fn assign_tags(rows: &mut [Row]) {
    let mut used: HashSet<char> = HashSet::new();
    for r in rows.iter_mut() {
        if r.tag != '*' && !used.insert(r.tag) {
            r.tag = '*';
        }
    }
    for r in rows.iter_mut().filter(|r| r.tag == '*') {
        r.tag = assign_tag(&r.name(), &used);
        used.insert(r.tag);
    }
}
