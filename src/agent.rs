use crate::json::Json;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ROTATE_BYTES: u64 = 256 * 1024;
const MSG_MAX: usize = 200;
const TARGET_MAX: usize = 80;
const PATH_MAX: usize = 300;
const STDIN_MAX: u64 = 16 * 1024 * 1024;

pub const AGENTS: [&str; 3] = ["claude", "codex", "gemini"];

pub fn hook_events(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &[
            "SessionStart",
            "UserPromptSubmit",
            "PostToolUse",
            "PostToolUseFailure",
            "PermissionRequest",
            "Notification",
            "Stop",
            "StopFailure",
            "SubagentStop",
            "SessionEnd",
        ],
        "codex" => &[
            "SessionStart",
            "UserPromptSubmit",
            "PostToolUse",
            "PermissionRequest",
            "Stop",
            "SubagentStop",
            "SessionEnd",
        ],
        "gemini" => &[
            "SessionStart",
            "BeforeAgent",
            "AfterTool",
            "Notification",
            "AfterAgent",
            "SessionEnd",
        ],
        _ => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    Waiting,
    Done,
    Error,
    Exited,
}

impl State {
    pub const ALL: [State; 5] =
        [State::Working, State::Waiting, State::Done, State::Error, State::Exited];

    pub fn parse(text: &str) -> Option<State> {
        State::ALL.into_iter().find(|s| s.as_str() == text)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Working => "working",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Error => "error",
            State::Exited => "exited",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Event {
    pub t: u64,
    pub agent: String,
    pub by: String,
    pub session: Option<String>,
    pub state: Option<State>,
    pub msg: Option<String>,
    pub tool: Option<String>,
    pub path: Option<String>,
    pub pane: Option<String>,
    pub pid: Option<u32>,
    pub code: Option<i32>,
    pub sub: bool,
}

impl Event {
    pub fn new(t: u64, agent: &str, by: &str) -> Event {
        Event { t, agent: agent.to_string(), by: by.to_string(), ..Event::default() }
    }

    pub fn to_json(&self) -> Json {
        let mut o = vec![
            ("t".to_string(), Json::Num(self.t as f64)),
            ("agent".to_string(), Json::Str(self.agent.clone())),
            ("by".to_string(), Json::Str(self.by.clone())),
        ];
        let state = self.state.map(|s| s.as_str().to_string());
        let text = [
            ("session", &self.session),
            ("state", &state),
            ("msg", &self.msg),
            ("tool", &self.tool),
            ("path", &self.path),
            ("pane", &self.pane),
        ];
        for (key, val) in text {
            if let Some(v) = val {
                o.push((key.to_string(), Json::Str(v.clone())));
            }
        }
        if let Some(p) = self.pid {
            o.push(("pid".to_string(), Json::Num(p as f64)));
        }
        if let Some(c) = self.code {
            o.push(("code".to_string(), Json::Num(c as f64)));
        }
        if self.sub {
            o.push(("sub".to_string(), Json::Bool(true)));
        }
        Json::Obj(o)
    }

    pub fn to_line(&self) -> String {
        format!("{}\n", self.to_json())
    }

    pub fn from_json(j: &Json) -> Option<Event> {
        let text = |k: &str| j.str_at(k).map(str::to_string);
        Some(Event {
            t: j.get("t")?.as_u64()?,
            agent: j.str_at("agent")?.to_string(),
            by: j.str_at("by")?.to_string(),
            session: text("session"),
            state: j.str_at("state").and_then(State::parse),
            msg: text("msg"),
            tool: text("tool"),
            path: text("path"),
            pane: text("pane"),
            pid: j.get("pid").and_then(Json::as_u64).and_then(|p| u32::try_from(p).ok()),
            code: j.get("code").and_then(Json::as_i64).and_then(|c| i32::try_from(c).ok()),
            sub: j.get("sub").and_then(Json::as_bool).unwrap_or(false),
        })
    }

    pub fn parse_line(line: &str) -> Option<Event> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        Event::from_json(&Json::parse(line).ok()?)
    }
}

pub fn event_path(git_dir: &Path) -> PathBuf {
    git_dir.join("lazier").join("agent.jsonl")
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut old = path.as_os_str().to_os_string();
    old.push(".1");
    PathBuf::from(old)
}

fn rotate_if_big(path: &Path) {
    let big = fs::metadata(path).is_ok_and(|m| m.len() > ROTATE_BYTES);
    if big {
        let _ = fs::rename(path, rotated_path(path));
    }
}

fn open_for_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub fn append(git_dir: &Path, event: &Event) -> io::Result<()> {
    let path = event_path(git_dir);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    rotate_if_big(&path);
    let mut file = open_for_append(&path)?;
    file.write_all(event.to_line().as_bytes())
}

pub fn read_new(path: &Path, offset: u64) -> (Vec<Event>, u64) {
    let Ok(mut file) = File::open(path) else {
        return (Vec::new(), 0);
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return (Vec::new(), offset);
    };
    let start = if len < offset { 0 } else { offset };
    if len == start {
        return (Vec::new(), start);
    }
    let mut buf = Vec::new();
    let read = file
        .seek(SeekFrom::Start(start))
        .and_then(|_| (&mut file).take(len - start).read_to_end(&mut buf));
    let Some(end) = read.ok().and_then(|_| buf.iter().rposition(|&b| b == b'\n')) else {
        return (Vec::new(), start);
    };
    let events = buf[..end]
        .split(|&b| b == b'\n')
        .filter_map(|l| std::str::from_utf8(l).ok().and_then(Event::parse_line))
        .collect();
    (events, start + end as u64 + 1)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub root: PathBuf,
    pub git_dir: PathBuf,
}

fn git_dir_at(dir: &Path) -> Option<PathBuf> {
    let dot = dir.join(".git");
    if fs::metadata(&dot).ok()?.is_dir() {
        return Some(dot);
    }
    let text = fs::read_to_string(&dot).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    (!line.is_empty()).then(|| dir.join(line))
}

pub fn find_repo(cwd: &Path) -> Option<Repo> {
    cwd.ancestors()
        .find_map(|dir| git_dir_at(dir).map(|git_dir| Repo { root: dir.to_path_buf(), git_dir }))
}

#[cfg(test)]
pub fn git_dir_of(cwd: &Path) -> Option<PathBuf> {
    find_repo(cwd).map(|r| r.git_dir)
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn tmux_pane() -> Option<String> {
    std::env::var("TMUX_PANE").ok().filter(|p| !p.is_empty())
}

fn cut(text: &str, max: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or("").chars().take(max).collect()
}

fn some_cut(text: Option<&str>, max: usize) -> Option<String> {
    let s = cut(text?, max);
    (!s.is_empty()).then_some(s)
}

fn relative(file: &str, root: &Path) -> String {
    match Path::new(file).strip_prefix(root) {
        Ok(r) if r.as_os_str().is_empty() => ".".to_string(),
        Ok(r) => {
            r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
        }
        Err(_) => file.to_string(),
    }
}

fn target_of(input: &Json, root: &Path) -> Option<(String, bool)> {
    let tool_input = input.get("tool_input")?;
    for key in ["file_path", "notebook_path"] {
        if let Some(p) = tool_input.str_at(key) {
            return Some((relative(p, root), true));
        }
    }
    ["command", "pattern", "url", "query"]
        .into_iter()
        .find_map(|k| tool_input.str_at(k))
        .map(|s| (s.to_string(), false))
}

fn set_tool(ev: &mut Event, input: &Json, root: &Path) {
    ev.tool = input.str_at("tool_name").map(str::to_string);
    if let Some((target, is_path)) = target_of(input, root) {
        ev.msg = some_cut(Some(&target), TARGET_MAX);
        ev.path = is_path.then(|| cut(&target, PATH_MAX));
    }
}

fn permission_msg(ev: &Event) -> String {
    let tool = ev.tool.as_deref().unwrap_or("a tool");
    let target = ev.msg.as_deref().unwrap_or("");
    format!("permission: {tool} {target}").trim().to_string()
}

fn notification_waits(input: &Json) -> bool {
    match input.str_at("notification_type") {
        Some(kind) => matches!(
            kind,
            "permission_prompt"
                | "ToolPermission"
                | "elicitation_dialog"
                | "elicitation_url_dialog"
                | "agent_needs_input"
        ),
        None => {
            let text = input.str_at("message").unwrap_or("").to_lowercase();
            !text.contains("waiting for your input")
        }
    }
}

fn canonical_event<'a>(agent: &str, name: &'a str) -> &'a str {
    match (agent, name) {
        (_, "PostToolUseFailure") => "PostToolUse",
        ("gemini", "BeforeAgent") => "UserPromptSubmit",
        ("gemini", "AfterAgent") => "Stop",
        ("gemini", "AfterTool") => "PostToolUse",
        _ => name,
    }
}

pub fn event_means(agent: &str, name: &str) -> &'static str {
    match canonical_event(agent, name) {
        "UserPromptSubmit" => "working: the prompt",
        "PostToolUse" => "working: the tool and its target",
        "PermissionRequest" => "waiting: the tool that asks",
        "Notification" => "waiting: only when it needs you",
        "Stop" => "done: the last answer",
        "StopFailure" => "error: the failure text",
        "SubagentStop" => "no state: counts a subagent run",
        "SessionStart" => "no state: notes the session",
        "SessionEnd" => "exited",
        _ => "ignored",
    }
}

fn failure_text(input: &Json) -> Option<String> {
    let text = ["last_assistant_message", "error_details", "error"]
        .into_iter()
        .find_map(|k| some_cut(input.str_at(k), MSG_MAX));
    text.or(Some("stopped on an error".to_string()))
}

fn stop_text(input: &Json) -> Option<String> {
    let text = input.str_at("last_assistant_message").or(input.str_at("prompt_response"));
    some_cut(text, MSG_MAX)
}

pub fn hook_event(
    agent: &str,
    input: &Json,
    root: &Path,
    t: u64,
    pane: Option<String>,
) -> Option<Event> {
    let mut ev = Event::new(t, agent, "hook");
    ev.session = input.str_at("session_id").map(str::to_string);
    ev.pane = pane;
    match canonical_event(agent, input.str_at("hook_event_name")?) {
        "UserPromptSubmit" => {
            ev.state = Some(State::Working);
            ev.msg = some_cut(input.str_at("prompt"), MSG_MAX);
        }
        "PostToolUse" => {
            ev.state = Some(State::Working);
            set_tool(&mut ev, input, root);
        }
        "PermissionRequest" => {
            ev.state = Some(State::Waiting);
            set_tool(&mut ev, input, root);
            ev.msg = some_cut(Some(&permission_msg(&ev)), MSG_MAX);
        }
        "Notification" => {
            if !notification_waits(input) {
                return None;
            }
            ev.state = Some(State::Waiting);
            ev.msg = some_cut(input.str_at("message"), MSG_MAX);
        }
        "Stop" => {
            ev.state = Some(State::Done);
            ev.msg = stop_text(input);
        }
        "StopFailure" => {
            ev.state = Some(State::Error);
            ev.msg = failure_text(input);
        }
        "SubagentStop" => {
            ev.sub = true;
            ev.msg = Some("subagent done".to_string());
        }
        "SessionStart" => ev.msg = Some("session started".to_string()),
        "SessionEnd" => {
            ev.state = Some(State::Exited);
            ev.msg = Some("session ended".to_string());
        }
        _ => return None,
    }
    Some(ev)
}

pub fn ingest(agent: &str, input: &str, t: u64, pane: Option<String>) -> Option<()> {
    let json = Json::parse(input).ok()?;
    let repo = find_repo(Path::new(json.str_at("cwd")?))?;
    let ev = hook_event(agent, &json, &repo.root, t, pane)?;
    append(&repo.git_dir, &ev).ok()
}

pub fn hook(agent: &str) {
    let mut text = String::new();
    let read = io::stdin().lock().take(STDIN_MAX).read_to_string(&mut text);
    if read.is_ok() {
        let _ = ingest(agent, &text, unix_now(), tmux_pane());
    }
}

pub fn report_event(agent: &str, state: State, msg: Option<&str>, t: u64) -> Event {
    let mut ev = Event::new(t, agent, "report");
    ev.state = Some(state);
    ev.msg = some_cut(msg, MSG_MAX);
    ev.pane = tmux_pane();
    ev
}

pub fn report(agent: &str, state: State, msg: Option<&str>) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let repo = find_repo(&cwd).ok_or("this folder is not in a git worktree")?;
    let ev = report_event(agent, state, msg, unix_now());
    append(&repo.git_dir, &ev).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn keep_running_on_interrupt() {
    unsafe extern "C" {
        fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn nothing(_: i32) {}
    unsafe {
        signal(2, nothing);
        signal(3, nothing);
    }
}

#[cfg(windows)]
fn keep_running_on_interrupt() {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    unsafe extern "system" fn handled(_: u32) -> i32 {
        1
    }
    unsafe {
        SetConsoleCtrlHandler(Some(handled), 1);
    }
}

#[cfg(not(any(unix, windows)))]
fn keep_running_on_interrupt() {}

fn exit_code(status: &ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    1
}

fn run_agent_name(cmd: &str) -> String {
    let name = Path::new(cmd).file_name().and_then(|n| n.to_str());
    name.unwrap_or(cmd).to_string()
}

fn run_event(agent: &str, state: State, pid: Option<u32>, code: Option<i32>) -> Event {
    let mut ev = Event::new(unix_now(), agent, "run");
    ev.state = Some(state);
    ev.pid = pid;
    ev.code = code;
    ev
}

pub fn run_in(repo: Option<&Repo>, cmd: &[String]) -> i32 {
    let log = |ev: Event| {
        if let Some(r) = repo {
            let _ = append(&r.git_dir, &ev);
        }
    };
    let agent = run_agent_name(&cmd[0]);
    keep_running_on_interrupt();
    let mut child = match Command::new(&cmd[0]).args(&cmd[1..]).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("lazier: cannot run {}: {e}", cmd[0]);
            log(run_event(&agent, State::Exited, None, Some(127)));
            return 127;
        }
    };
    let pid = child.id();
    let mut start = run_event(&agent, State::Working, Some(pid), None);
    start.pane = tmux_pane();
    log(start);
    let code = child.wait().map_or(1, |s| exit_code(&s));
    log(run_event(&agent, State::Exited, Some(pid), Some(code)));
    code
}

pub fn run(cmd: &[String]) -> i32 {
    let repo = std::env::current_dir().ok().and_then(|d| find_repo(&d));
    run_in(repo.as_ref(), cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_event_has_a_plain_meaning() {
        assert_eq!(event_means("claude", "PermissionRequest"), "waiting: the tool that asks");
        assert_eq!(event_means("gemini", "AfterAgent"), "done: the last answer");
        assert_eq!(event_means("gemini", "BeforeAgent"), "working: the prompt");
        assert_eq!(event_means("claude", "PostToolUseFailure"), "working: the tool and its target");
        assert_eq!(event_means("codex", "Nope"), "ignored");
        for agent in AGENTS {
            for name in hook_events(agent) {
                assert_ne!(event_means(agent, name), "ignored", "{agent} {name}");
            }
        }
    }
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("lazier-agent-{}-{name}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        crate::git::canonical(&dir).unwrap()
    }

    fn fake_repo(name: &str) -> (PathBuf, PathBuf) {
        let root = temp_dir(name);
        fs::create_dir_all(root.join(".git")).unwrap();
        let git_dir = root.join(".git");
        (root, git_dir)
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "commit.gpgsign=false", "-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn sample(name: &str, extra: &str) -> Json {
        let text =
            format!(r#"{{"session_id":"s1","cwd":"/r/wt","hook_event_name":"{name}"{extra}}}"#);
        Json::parse(&text).unwrap()
    }

    fn map_for(agent: &str, name: &str, extra: &str) -> Option<Event> {
        hook_event(agent, &sample(name, extra), Path::new("/r/wt"), 100, None)
    }

    fn map(name: &str, extra: &str) -> Option<Event> {
        map_for("claude", name, extra)
    }

    #[test]
    fn state_names_round_trip() {
        for s in State::ALL {
            assert_eq!(State::parse(s.as_str()), Some(s));
        }
        assert_eq!(State::parse("idle"), None);
        assert_eq!(State::parse("Working"), None);
    }

    #[test]
    fn event_lines_round_trip() {
        let ev = Event {
            t: 1_700_000_000,
            agent: "cl\"aude".into(),
            by: "hook".into(),
            session: Some("s\\1".into()),
            state: Some(State::Waiting),
            msg: Some("line\nbreak \u{1F600} \u{1}".into()),
            tool: Some("Bash".into()),
            path: Some("src/a b.rs".into()),
            pane: Some("%3".into()),
            pid: Some(4242),
            code: Some(-1),
            sub: true,
        };
        let line = ev.to_line();
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(Event::parse_line(&line), Some(ev));
    }

    #[test]
    fn small_events_leave_out_empty_fields() {
        let ev = Event::new(5, "a", "report");
        assert_eq!(ev.to_line(), "{\"t\":5,\"agent\":\"a\",\"by\":\"report\"}\n");
        assert_eq!(Event::parse_line(&ev.to_line()), Some(ev));
    }

    #[test]
    fn bad_lines_give_nothing() {
        let bad = [
            "",
            "  ",
            "{",
            "[]",
            "{\"t\":1}",
            "{\"t\":1,\"agent\":\"a\"}",
            "{\"t\":-1,\"agent\":\"a\",\"by\":\"run\"}",
            "{\"t\":\"1\",\"agent\":\"a\",\"by\":\"run\"}",
        ];
        for line in bad {
            assert_eq!(Event::parse_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn unknown_state_is_dropped_but_line_stays() {
        let line = "{\"t\":1,\"agent\":\"a\",\"by\":\"run\",\"state\":\"napping\",\"msg\":\"x\"}";
        let ev = Event::parse_line(line).unwrap();
        assert_eq!(ev.state, None);
        assert_eq!(ev.msg.as_deref(), Some("x"));
    }

    #[test]
    fn append_and_read_with_offsets() {
        let (_root, git_dir) = fake_repo("append");
        let path = event_path(&git_dir);
        assert_eq!(read_new(&path, 0), (vec![], 0));
        let a = Event::new(1, "a", "run");
        let b = Event::new(2, "b", "run");
        append(&git_dir, &a).unwrap();
        let (got, off) = read_new(&path, 0);
        assert_eq!(got, vec![a.clone()]);
        assert_eq!(off, a.to_line().len() as u64);
        assert_eq!(read_new(&path, off), (vec![], off));
        append(&git_dir, &b).unwrap();
        let (got, off2) = read_new(&path, off);
        assert_eq!(got, vec![b.clone()]);
        assert_eq!(off2, (a.to_line().len() + b.to_line().len()) as u64);
    }

    #[test]
    fn partial_last_line_waits_for_its_newline() {
        let (_root, git_dir) = fake_repo("partial");
        let path = event_path(&git_dir);
        let a = Event::new(1, "a", "run");
        append(&git_dir, &a).unwrap();
        let first = a.to_line().len() as u64;
        let b = Event::new(2, "b", "run").to_line();
        let (head, tail) = b.split_at(10);
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(head.as_bytes()).unwrap();
        let (got, off) = read_new(&path, 0);
        assert_eq!(got, vec![a]);
        assert_eq!(off, first);
        assert_eq!(read_new(&path, off), (vec![], first));
        f.write_all(tail.as_bytes()).unwrap();
        let (got, off) = read_new(&path, off);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agent, "b");
        assert_eq!(off, first + b.len() as u64);
    }

    #[test]
    fn bad_lines_are_skipped_in_the_file() {
        let (_root, git_dir) = fake_repo("badlines");
        let path = event_path(&git_dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let good = Event::new(3, "g", "run").to_line();
        let mut bytes = format!("junk\n\n{{\"t\":1}}\n{good}").into_bytes();
        bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
        fs::write(&path, bytes).unwrap();
        let (got, off) = read_new(&path, 0);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agent, "g");
        assert_eq!(off, fs::metadata(&path).unwrap().len());
    }

    #[test]
    fn shorter_file_starts_again_at_zero() {
        let (_root, git_dir) = fake_repo("short");
        let path = event_path(&git_dir);
        append(&git_dir, &Event::new(1, "a", "run")).unwrap();
        append(&git_dir, &Event::new(2, "b", "run")).unwrap();
        let (_, off) = read_new(&path, 0);
        fs::write(&path, Event::new(9, "c", "run").to_line()).unwrap();
        let (got, off2) = read_new(&path, off);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agent, "c");
        assert_eq!(off2, fs::metadata(&path).unwrap().len());
        fs::remove_file(&path).unwrap();
        assert_eq!(read_new(&path, off2), (vec![], 0));
    }

    #[test]
    fn big_file_rotates_once() {
        let (_root, git_dir) = fake_repo("rotate");
        let path = event_path(&git_dir);
        let mut big = Event::new(1, "a", "run");
        big.msg = Some("x".repeat(MSG_MAX));
        let mut n = 0;
        while fs::metadata(&path).map_or(0, |m| m.len()) <= ROTATE_BYTES {
            append(&git_dir, &big).unwrap();
            n += 1;
        }
        assert!(!rotated_path(&path).exists());
        append(&git_dir, &Event::new(2, "new", "run")).unwrap();
        let old = fs::read_to_string(rotated_path(&path)).unwrap();
        assert_eq!(old.lines().count(), n);
        let now = fs::read_to_string(&path).unwrap();
        assert_eq!(now.lines().count(), 1);
        assert!(now.contains("\"new\""));
        let (got, _) = read_new(&path, 0);
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn finds_git_dir_of_a_main_worktree() {
        let root = temp_dir("main");
        git(&root, &["init", "-q"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "x"]);
        let sub = root.join("a").join("b");
        fs::create_dir_all(&sub).unwrap();
        assert_eq!(git_dir_of(&root), Some(root.join(".git")));
        assert_eq!(git_dir_of(&sub), Some(root.join(".git")));
        assert_eq!(find_repo(&sub).unwrap().root, root);
    }

    #[test]
    fn finds_git_dir_of_a_linked_worktree() {
        let root = temp_dir("linked");
        git(&root, &["init", "-q"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "x"]);
        let wt = root.join("wt-one");
        git(&root, &["worktree", "add", "-q", "-b", "one", wt.to_str().unwrap()]);
        let sub = wt.join("deep");
        fs::create_dir_all(&sub).unwrap();
        let got = crate::git::canonical(&git_dir_of(&sub).unwrap()).unwrap();
        let want =
            crate::git::canonical(&root.join(".git").join("worktrees").join("wt-one")).unwrap();
        assert_eq!(got, want);
        assert_eq!(find_repo(&sub).unwrap().root, wt);
        assert_eq!(git_dir_of(&root), Some(root.join(".git")));
    }

    #[test]
    fn follows_a_relative_gitdir_line() {
        let root = temp_dir("relative");
        fs::create_dir_all(root.join("real")).unwrap();
        fs::write(root.join(".git"), "gitdir: real\n").unwrap();
        assert_eq!(git_dir_at(&root), Some(root.join("real")));
        fs::write(root.join(".git"), "nonsense\n").unwrap();
        assert_eq!(git_dir_at(&root), None);
    }

    #[test]
    fn maps_user_prompt() {
        let ev = map("UserPromptSubmit", r#","prompt":"  \nfix the bug\nsecond line""#).unwrap();
        assert_eq!(ev.state, Some(State::Working));
        assert_eq!(ev.msg.as_deref(), Some("fix the bug"));
        assert_eq!((ev.agent.as_str(), ev.by.as_str()), ("claude", "hook"));
        assert_eq!(ev.session.as_deref(), Some("s1"));
        assert_eq!(ev.t, 100);
        let long = format!(r#","prompt":"{}""#, "y".repeat(500));
        assert_eq!(map("UserPromptSubmit", &long).unwrap().msg.unwrap().chars().count(), 200);
    }

    #[test]
    fn maps_tool_use_with_a_relative_path() {
        let extra =
            r#","tool_name":"Edit","tool_input":{"file_path":"/r/wt/src/a.rs","old_string":"x"}"#;
        let ev = map("PostToolUse", extra).unwrap();
        assert_eq!(ev.state, Some(State::Working));
        assert_eq!(ev.tool.as_deref(), Some("Edit"));
        assert_eq!(ev.path.as_deref(), Some("src/a.rs"));
        assert_eq!(ev.msg, ev.path);
        let far = r#","tool_name":"Read","tool_input":{"file_path":"/elsewhere/x.txt"}"#;
        assert_eq!(map("PostToolUse", far).unwrap().path.as_deref(), Some("/elsewhere/x.txt"));
    }

    #[test]
    fn maps_bash_and_pattern_targets() {
        let long = "e".repeat(200);
        let extra =
            format!(r#","tool_name":"Bash","tool_input":{{"command":"echo {long}\nsecond"}}"#);
        let ev = map("PostToolUse", &extra).unwrap();
        assert_eq!(ev.tool.as_deref(), Some("Bash"));
        assert_eq!(ev.msg.as_ref().unwrap().chars().count(), 80);
        assert!(ev.msg.as_ref().unwrap().starts_with("echo eee"));
        assert_eq!(ev.path, None);
        let grep = map("PostToolUse", r#","tool_name":"Grep","tool_input":{"pattern":"fn main"}"#)
            .unwrap();
        assert_eq!(grep.msg.as_deref(), Some("fn main"));
        let bare =
            map("PostToolUse", r#","tool_name":"TodoWrite","tool_input":{"todos":[]}"#).unwrap();
        assert_eq!((bare.msg, bare.path), (None, None));
    }

    #[test]
    fn maps_notifications() {
        let ask = r#","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt""#;
        let ev = map("Notification", ask).unwrap();
        assert_eq!(ev.state, Some(State::Waiting));
        assert_eq!(ev.msg.as_deref(), Some("Claude needs your permission to use Bash"));
        let idle =
            r#","message":"Claude is waiting for your input","notification_type":"idle_prompt""#;
        assert_eq!(map("Notification", idle), None);
        let old_idle = r#","message":"Claude is waiting for your input""#;
        assert_eq!(map("Notification", old_idle), None);
        let old_ask = r#","message":"Claude needs your permission to use Edit""#;
        assert_eq!(map("Notification", old_ask).unwrap().state, Some(State::Waiting));
        let other = r#","message":"signed in","notification_type":"auth_success""#;
        assert_eq!(map("Notification", other), None);
    }

    #[test]
    fn maps_permission_request() {
        let extra = r#","tool_name":"Bash","tool_input":{"command":"rm -rf x"}"#;
        let ev = map("PermissionRequest", extra).unwrap();
        assert_eq!(ev.state, Some(State::Waiting));
        assert_eq!(ev.tool.as_deref(), Some("Bash"));
        assert_eq!(ev.msg.as_deref(), Some("permission: Bash rm -rf x"));
    }

    #[test]
    fn maps_stop_and_session_events() {
        let stop = map("Stop", r#","last_assistant_message":"All done.\nMore""#).unwrap();
        assert_eq!(stop.state, Some(State::Done));
        assert_eq!(stop.msg.as_deref(), Some("All done."));
        assert_eq!(map("Stop", "").unwrap().msg, None);
        let sub = map("SubagentStop", r#","agent_id":"a","agent_type":"Explore""#).unwrap();
        assert!(sub.sub);
        assert_eq!(sub.state, None);
        let start = map("SessionStart", r#","source":"startup""#).unwrap();
        assert_eq!((start.state, start.msg.as_deref()), (None, Some("session started")));
        let end = map("SessionEnd", r#","reason":"other""#).unwrap();
        assert_eq!(end.state, Some(State::Exited));
    }

    #[test]
    fn maps_gemini_event_names() {
        let prompt = map_for("gemini", "BeforeAgent", r#","prompt":"hi""#).unwrap();
        assert_eq!((prompt.agent.as_str(), prompt.state), ("gemini", Some(State::Working)));
        let tool = r#","tool_name":"run_shell_command","tool_input":{"command":"ls"}"#;
        let after = map_for("gemini", "AfterTool", tool).unwrap();
        assert_eq!(after.msg.as_deref(), Some("ls"));
        let done = map_for("gemini", "AfterAgent", r#","prompt_response":"fine""#).unwrap();
        assert_eq!((done.state, done.msg.as_deref()), (Some(State::Done), Some("fine")));
        let ask = r#","notification_type":"ToolPermission","message":"allow ls?""#;
        assert_eq!(map_for("gemini", "Notification", ask).unwrap().state, Some(State::Waiting));
        assert_eq!(map_for("gemini", "BeforeTool", tool), None);
        assert_eq!(map_for("claude", "BeforeAgent", r#","prompt":"hi""#), None);
    }

    #[test]
    fn maps_codex_events_like_claude() {
        let stop =
            map_for("codex", "Stop", r#","last_assistant_message":"ok","turn_id":"t""#).unwrap();
        assert_eq!((stop.agent.as_str(), stop.state), ("codex", Some(State::Done)));
        let ask = r#","tool_name":"Bash","tool_input":{"command":"make"}"#;
        assert_eq!(map_for("codex", "PermissionRequest", ask).unwrap().state, Some(State::Waiting));
    }

    #[test]
    fn ignores_other_events_and_bad_samples() {
        assert_eq!(map("PreToolUse", r#","tool_name":"Bash""#), None);
        assert_eq!(hook_event("claude", &Json::Null, Path::new("/"), 1, None), None);
        assert_eq!(
            hook_event("claude", &Json::parse("{}").unwrap(), Path::new("/"), 1, None),
            None
        );
    }

    #[test]
    fn keeps_the_pane() {
        let ev =
            hook_event("claude", &sample("Stop", ""), Path::new("/r/wt"), 1, Some("%7".into()))
                .unwrap();
        assert_eq!(ev.pane.as_deref(), Some("%7"));
    }

    #[test]
    fn every_hooked_event_maps_to_a_line() {
        let tool = r#","tool_name":"Bash","tool_input":{"command":"ls"},"message":"m""#;
        for agent in AGENTS {
            assert!(!hook_events(agent).is_empty(), "{agent}");
            for name in hook_events(agent) {
                let kind = if agent == "gemini" { "ToolPermission" } else { "permission_prompt" };
                let extra = format!(r#"{tool},"notification_type":"{kind}""#);
                assert!(map_for(agent, name, &extra).is_some(), "{agent} {name}");
            }
        }
        assert!(hook_events("nobody").is_empty());
    }

    #[test]
    fn ingest_writes_one_line_in_the_worktree_git_dir() {
        let (root, git_dir) = fake_repo("ingest");
        let sub = root.join("src");
        fs::create_dir_all(&sub).unwrap();
        let input = Json::Obj(vec![
            ("hook_event_name".into(), Json::Str("UserPromptSubmit".into())),
            ("session_id".into(), Json::Str("abc".into())),
            ("cwd".into(), Json::Str(sub.to_string_lossy().into_owned())),
            ("prompt".into(), Json::Str("do it".into())),
        ]);
        assert_eq!(ingest("claude", &input.to_string(), 77, None), Some(()));
        let (got, _) = read_new(&event_path(&git_dir), 0);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].t, 77);
        assert_eq!(got[0].msg.as_deref(), Some("do it"));
        assert_eq!(ingest("claude", "not json", 1, None), None);
        assert_eq!(ingest("claude", "{\"hook_event_name\":\"Stop\"}", 1, None), None);
    }

    #[test]
    fn ingest_outside_a_repo_writes_nothing() {
        let dir = temp_dir("outside");
        if find_repo(&dir).is_none() {
            let cwd = Json::Str(dir.to_string_lossy().into_owned());
            let text = format!("{{\"hook_event_name\":\"Stop\",\"cwd\":{cwd}}}");
            assert_eq!(ingest("claude", &text, 1, None), None);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        }
    }

    #[test]
    fn report_events_carry_state_and_message() {
        let ev = report_event("codex", State::Error, Some("tests fail\nmore"), 9);
        assert_eq!(ev.by, "report");
        assert_eq!(ev.agent, "codex");
        assert_eq!(ev.state, Some(State::Error));
        assert_eq!(ev.msg.as_deref(), Some("tests fail"));
        assert_eq!(report_event("a", State::Done, None, 1).msg, None);
        assert_eq!(report_event("a", State::Done, Some("  "), 1).msg, None);
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Vec<String> {
        vec!["sh".into(), "-c".into(), script.into()]
    }

    #[cfg(unix)]
    #[test]
    fn run_logs_start_and_end_and_returns_the_code() {
        let (root, git_dir) = fake_repo("run");
        let repo = find_repo(&root).unwrap();
        assert_eq!(run_in(Some(&repo), &sh("exit 7")), 7);
        let (got, _) = read_new(&event_path(&git_dir), 0);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].agent.as_str(), got[0].by.as_str()), ("sh", "run"));
        assert_eq!(got[0].state, Some(State::Working));
        assert!(got[0].pid.is_some());
        assert_eq!(got[1].state, Some(State::Exited));
        assert_eq!(got[1].code, Some(7));
        assert_eq!(got[1].pid, got[0].pid);
    }

    #[cfg(unix)]
    #[test]
    fn run_maps_a_signal_to_128_plus_the_number() {
        assert_eq!(run_in(None, &sh("kill -9 $$")), 137);
        assert_eq!(run_in(None, &sh("kill -15 $$")), 143);
        assert_eq!(run_in(None, &sh("exit 0")), 0);
    }

    #[cfg(unix)]
    #[test]
    fn run_reports_a_missing_program() {
        let (root, git_dir) = fake_repo("runmissing");
        let repo = find_repo(&root).unwrap();
        let cmd = vec!["/no/such/program-lazier".to_string()];
        assert_eq!(run_in(Some(&repo), &cmd), 127);
        let (got, _) = read_new(&event_path(&git_dir), 0);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].code, Some(127));
        assert_eq!(got[0].agent, "program-lazier");
    }

    #[test]
    fn maps_failures() {
        let extra = r#","error":"rate_limit","error_details":"429","last_assistant_message":"API Error: Rate limit reached\nmore""#;
        let ev = map("StopFailure", extra).unwrap();
        assert_eq!(ev.state, Some(State::Error));
        assert_eq!(ev.msg.as_deref(), Some("API Error: Rate limit reached"));
        let ev =
            map("StopFailure", r#","error":"server_error","error_details":"overloaded""#).unwrap();
        assert_eq!(ev.msg.as_deref(), Some("overloaded"));
        assert_eq!(
            map("StopFailure", r#","error":"unknown""#).unwrap().msg.as_deref(),
            Some("unknown")
        );
        let ev = map("StopFailure", "").unwrap();
        assert_eq!(
            (ev.state, ev.msg.as_deref()),
            (Some(State::Error), Some("stopped on an error"))
        );
        let tool = r#","tool_name":"Bash","tool_input":{"command":"npm test"},"error":"Exit code 1","is_interrupt":false"#;
        let ev = map("PostToolUseFailure", tool).unwrap();
        assert_eq!(ev.state, Some(State::Working));
        assert_eq!(ev.tool.as_deref(), Some("Bash"));
        assert_eq!(ev.msg.as_deref(), Some("npm test"));
    }

    #[cfg(unix)]
    #[test]
    fn the_event_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (_root, git_dir) = fake_repo("private");
        append(&git_dir, &Event::new(1, "a", "run")).unwrap();
        let mode = fs::metadata(event_path(&git_dir)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let mut big = Event::new(1, "a", "run");
        big.msg = Some("x".repeat(MSG_MAX));
        while fs::metadata(event_path(&git_dir)).unwrap().len() <= ROTATE_BYTES {
            append(&git_dir, &big).unwrap();
        }
        append(&git_dir, &big).unwrap();
        let mode = fs::metadata(event_path(&git_dir)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
