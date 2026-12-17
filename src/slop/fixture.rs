use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use super::model::{Env, Model, Out};
use super::time::Marks;
use super::view;
use crate::agent::{Event, State};
use crate::event::Msg;
use crate::git::slop::{
    BaseInfo, BriefReply, CommitLine, DiffReply, FileChange, Merge, Overlap, Request, RowId,
    RowMeta, SlopMsg, Summary,
};

pub const NOW: u64 = 1_800_000_000;

pub fn env(in_tmux: bool) -> Env {
    Env {
        settings: Box::new(|_| None),
        command: Box::new(|a| format!("/opt/bin/lazier hook {a}")),
        in_tmux,
    }
}

pub fn env_in(dir: &std::path::Path) -> Env {
    let dir = dir.to_path_buf();
    Env {
        settings: Box::new(move |a| Some(dir.join(format!("{a}.json")))),
        command: Box::new(|a| format!("/opt/bin/lazier hook {a}")),
        in_tmux: false,
    }
}

pub fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lazier-slop-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn meta(id: RowId, dir: &str, branch: &str, main: bool) -> RowMeta {
    RowMeta {
        id,
        path: PathBuf::from(format!("/work/{dir}")),
        git_dir: PathBuf::from(format!("/work/lazier/.git/worktrees/{dir}")),
        name: dir.to_string(),
        main,
        branch: Some(branch.to_string()),
        head: format!("{id:07}"),
        locked: false,
        prunable: false,
    }
}

pub fn file(path: &str, status: char, parts: &str, added: u32, removed: u32) -> FileChange {
    FileChange {
        path: path.to_string(),
        status,
        committed: parts.contains('C'),
        staged: parts.contains('S'),
        work: parts.contains('W'),
        added,
        removed,
    }
}

pub fn summary(
    id: RowId,
    branch: &str,
    ahead: u32,
    behind: u32,
    files: Vec<FileChange>,
    merge: Merge,
) -> Summary {
    let added = files.iter().map(|f| f.added).sum();
    let removed = files.iter().map(|f| f.removed).sum();
    Summary {
        id,
        branch: Some(branch.to_string()),
        head: format!("{id:07}"),
        merge_base: "0000001".to_string(),
        ahead,
        behind,
        dirty: files.iter().any(|f| f.work || f.staged),
        files,
        added,
        removed,
        last_change: 0,
        merge,
    }
}

pub fn ev(ago: u64, state: Option<State>, agent: &str, by: &str, msg: &str) -> Event {
    let mut e = Event::new(NOW - ago, agent, by);
    e.state = state;
    e.msg = Some(msg.to_string()).filter(|m| !m.is_empty());
    e.session = Some("4f1c".to_string());
    e
}

pub fn tool(ago: u64, name: &str, target: &str) -> Event {
    let mut e = ev(ago, Some(State::Working), "claude", "hook", target);
    e.tool = Some(name.to_string());
    e
}

fn push(m: &mut Model, msg: SlopMsg) {
    m.update(Msg::Slop(msg));
}

fn feed(m: &mut Model, id: RowId, events: Vec<Event>) {
    m.take_events(id, events);
}

pub fn sample() -> Model {
    let base = BaseInfo { name: "main".into(), id: "5444296aa".into(), short: "5444296".into() };
    let mut m = Model::new(PathBuf::from("/work/lazier"), "lazier".into(), base, env(false));
    m.now = NOW;
    m.area = Rect::new(0, 0, 160, 45);
    let metas = vec![
        meta(1, "lazier", "main", true),
        meta(2, "slop-board", "slop-board", false),
        meta(3, "merge-tree-check", "merge-tree-check", false),
        meta(4, "docs-slop", "docs-slop", false),
        meta(5, "watcher-ids", "watcher-ids", false),
        meta(6, "inotify-fallback", "inotify-fallback", false),
        meta(7, "bench-worktrees", "bench-worktrees", false),
    ];
    push(&mut m, SlopMsg::Rows(metas));
    m.out.clear();
    fill_agents(&mut m);
    fill_summaries(&mut m);
    m.update(Msg::Resize);
    m
}

fn fill_agents(m: &mut Model) {
    let mut wait = ev(
        120,
        Some(State::Waiting),
        "claude",
        "hook",
        "needs approval: Bash(cargo test --locked)",
    );
    wait.pane = Some("%4".into());
    feed(
        m,
        2,
        vec![
            ev(1200, Some(State::Working), "claude", "hook", "add a board for many agents"),
            tool(180, "Edit", "src/event.rs"),
            tool(150, "Bash", "cargo clippy --all-targets"),
            wait,
        ],
    );
    feed(m, 3, vec![ev(380, Some(State::Done), "claude", "hook", "tests pass, ready to land")]);
    feed(m, 4, vec![ev(1320, Some(State::Done), "claude", "hook", "README section written")]);
    feed(m, 5, vec![ev(2, Some(State::Working), "codex", "report", "editing src/git/watch.rs")]);
    feed(
        m,
        7,
        vec![ev(259_000, Some(State::Exited), "unknown", "run", "process exited with code 0")],
    );
    if let Some(r) = m.row_mut(6) {
        r.activity = NOW - 40;
    }
    for r in &mut m.rows {
        r.log.loaded = true;
    }
}

fn fill_summaries(m: &mut Model) {
    let board = vec![
        file("src/ui/board.rs", 'A', "CW", 201, 0),
        file("src/app.rs", 'M', "CS", 146, 40),
        file("src/event.rs", 'M', "CW", 22, 9),
        file("src/main.rs", 'M', "C", 18, 2),
        file("src/keys.rs", 'M', "C", 25, 45),
    ];
    let merge = vec![file("src/git/land.rs", 'A', "C", 98, 0), file("src/app.rs", 'M', "C", 62, 1)];
    let docs = vec![file("README.md", 'M', "C", 57, 0)];
    let watch =
        vec![file("src/git/watch.rs", 'M', "CW", 31, 12), file("src/event.rs", 'M', "S", 12, 4)];
    let inot =
        vec![file("src/git/watch.rs", 'M', "W", 28, 9), file("src/git/tests.rs", 'M', "W", 12, 3)];
    let bench =
        vec![file("bench/worktrees.sh", 'A', "C", 22, 0), file("bench/run.sh", 'M', "C", 9, 0)];
    let clash = |p: &[&str]| Merge::Conflict(p.iter().map(|s| s.to_string()).collect());
    let all = [
        summary(1, "main", 0, 0, vec![], Merge::Nothing),
        summary(2, "slop-board", 3, 0, board, Merge::Clean),
        summary(3, "merge-tree-check", 2, 1, merge, Merge::Clean),
        summary(4, "docs-slop", 1, 0, docs, clash(&["README.md"])),
        summary(5, "watcher-ids", 1, 0, watch, Merge::Clean),
        summary(6, "inotify-fallback", 0, 0, inot, Merge::Nothing),
        summary(7, "bench-worktrees", 4, 38, bench, clash(&["bench/run.sh", "bench/worktrees.sh"])),
    ];
    for s in all {
        push(m, SlopMsg::Summary(Box::new(s)));
    }
    let ov = |a, b, p: &str| Overlap { a, b, paths: vec![p.to_string()] };
    push(
        m,
        SlopMsg::Overlap(vec![
            ov(2, 3, "src/app.rs"),
            ov(2, 5, "src/event.rs"),
            ov(5, 6, "src/git/watch.rs"),
        ]),
    );
}

pub fn answer(m: &mut Model) {
    let reqs: Vec<Request> = std::mem::take(&mut m.out)
        .into_iter()
        .filter_map(|o| if let Out::Req(r) = o { Some(r) } else { None })
        .collect();
    for r in reqs {
        if let Some(msg) = reply(m, r) {
            push(m, msg);
        }
    }
}

const DIFF: &str = "@@ -19,6 +19,8 @@ pub enum Msg {\n     Refresh,\n     Dirty(Option<Vec<String>>),\n+    Lane(usize, Box<Msg>),\n }\n \n@@ -27,17 +29,19 @@ pub struct Out {\n     tx: Sender<Msg>,\n-    alive: Arc<AtomicBool>,\n+    lane: Option<usize>,\n }\n";

fn reply(m: &Model, r: Request) -> Option<SlopMsg> {
    match r {
        Request::Commits(id) => Some(SlopMsg::Commits { id, commits: commits_of(id) }),
        Request::Diff { id, path, seq, split } => {
            let part = |s: &str| if split { s.to_string() } else { String::new() };
            let reply = DiffReply {
                id,
                seq,
                path,
                vs_base: DIFF.to_string(),
                committed: part("@@ -0,0 +1,2 @@\n+committed one\n+committed two\n"),
                work: part("@@ -3,1 +3,1 @@\n-old line\n+new line\n"),
            };
            Some(SlopMsg::Diff(Box::new(reply)))
        }
        Request::Conflict { id, path, seq } => {
            let text = "## Install\n\n<<<<<<< main\nWith Rust 1.88 or later.\n=======\nWith Rust 1.85 or later.\n>>>>>>> docs-slop\n\n```sh\n";
            Some(SlopMsg::Conflict { id, seq, path, text: Some(text.to_string()) })
        }
        Request::Brief(id) => Some(SlopMsg::Brief(Box::new(brief_of(m, id)))),
        _ => None,
    }
}

pub fn commits_of(id: RowId) -> Vec<CommitLine> {
    let c = |i: &str, s: &str, ago: u64| CommitLine {
        id: i.into(),
        subject: s.into(),
        time: (NOW - ago) as i64,
    };
    match id {
        2 => vec![
            c("b71c2e0", "feat: draw the board rows", 1400),
            c("3c0e7aa", "feat: give each worktree an id", 1700),
            c("0d9a4f1", "feat: read --mode slop", 2000),
        ],
        _ => vec![c("77b02d4", "docs: describe slop mode", 1300)],
    }
}

fn brief_of(m: &Model, id: RowId) -> BriefReply {
    let r = m.row(id);
    BriefReply {
        id,
        branch: r.map(|r| r.name()).unwrap_or_default(),
        base: m.base.clone(),
        conflicts: r.map(|r| r.conflicts().to_vec()).unwrap_or_default(),
        commits: vec![CommitLine {
            id: "e91c4aa".into(),
            subject: "docs: install with --locked on rust 1.88".into(),
            time: 0,
        }],
    }
}

pub fn settle(m: &mut Model) {
    for _ in 0..3 {
        m.tick(m.now);
        m.sync();
        answer(m);
    }
}

pub fn draw(m: &mut Model, w: u16, h: u16) -> Terminal<TestBackend> {
    m.area = Rect::new(0, 0, w, h);
    m.tick(m.now);
    m.sync();
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    let marks = Marks::default();
    t.draw(|f| view::render(f, m, &marks)).unwrap();
    t
}

pub fn marks_of(m: &mut Model, w: u16, h: u16) -> Marks {
    m.area = Rect::new(0, 0, w, h);
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    let marks = Marks::default();
    t.draw(|f| view::render(f, m, &marks)).unwrap();
    marks
}
