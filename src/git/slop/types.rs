use std::path::PathBuf;

pub type RowId = u32;

#[derive(Clone, Debug, PartialEq)]
pub struct RowMeta {
    pub id: RowId,
    pub path: PathBuf,
    pub git_dir: PathBuf,
    pub name: String,
    pub main: bool,
    pub branch: Option<String>,
    pub head: String,
    pub locked: bool,
    pub prunable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BaseInfo {
    pub name: String,
    pub id: String,
    pub short: String,
}

#[derive(Clone, Debug)]
pub struct RepoInfo {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub name: String,
    pub base: BaseInfo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileChange {
    pub path: String,
    pub status: char,
    pub committed: bool,
    pub staged: bool,
    pub work: bool,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Merge {
    Nothing,
    Clean,
    Conflict(Vec<String>),
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub id: RowId,
    pub branch: Option<String>,
    pub head: String,
    pub merge_base: String,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileChange>,
    pub added: u32,
    pub removed: u32,
    pub dirty: bool,
    pub last_change: u64,
    pub merge: Merge,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Overlap {
    pub a: RowId,
    pub b: RowId,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommitLine {
    pub id: String,
    pub subject: String,
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffReply {
    pub id: RowId,
    pub seq: u64,
    pub path: String,
    pub vs_base: String,
    pub committed: String,
    pub work: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BriefReply {
    pub id: RowId,
    pub branch: String,
    pub base: BaseInfo,
    pub conflicts: Vec<String>,
    pub commits: Vec<CommitLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Land,
    Rebase,
    RebaseAll,
    Remove,
    NewWorktree,
    TmuxSelect,
    TmuxSend,
    Copy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub op: Op,
    pub id: Option<RowId>,
    pub ok: bool,
    pub refused: bool,
    pub can_force: bool,
    pub output: Vec<String>,
}

#[derive(Debug)]
pub enum SlopMsg {
    Rows(Vec<RowMeta>),
    Base(BaseInfo),
    Summary(Box<Summary>),
    Overlap(Vec<Overlap>),
    Activity { id: RowId, at: u64 },
    Agent(RowId),
    Watch { id: Option<RowId>, ok: bool },
    Commits { id: RowId, commits: Vec<CommitLine> },
    Diff(Box<DiffReply>),
    Conflict { id: RowId, seq: u64, path: String, text: Option<String> },
    Brief(Box<BriefReply>),
    Done(Done),
}

#[derive(Clone, Debug)]
pub enum Request {
    Refresh(RowId),
    RefreshAll,
    Commits(RowId),
    Diff { id: RowId, path: String, seq: u64, split: bool },
    Conflict { id: RowId, path: String, seq: u64 },
    Brief(RowId),
    Land { id: RowId, busy: bool },
    Rebase { id: RowId, busy: bool },
    RebaseAll { busy: Vec<RowId> },
    Remove { id: RowId, busy: bool, force: bool },
    NewWorktree { name: String },
    TmuxSelect { pane: String },
    TmuxSend { pane: String, text: String },
    Copy(String),
}
