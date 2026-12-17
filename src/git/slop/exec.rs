use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::types::{Done, Op, RowId};

pub const WRITE_LIMIT: Duration = Duration::from_secs(180);

pub struct Ran {
    pub ok: bool,
    pub lines: Vec<String>,
}

fn base(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("--literal-pathspecs").arg("-C").arg(dir).args(args);
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    cmd
}

pub fn read_git(dir: &Path, args: &[&str]) -> Option<Output> {
    base(dir, args).env("GIT_OPTIONAL_LOCKS", "0").output().ok()
}

pub fn read_text(dir: &Path, args: &[&str]) -> Option<String> {
    let out = read_git(dir, args)?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn read_ok(dir: &Path, args: &[&str]) -> bool {
    read_git(dir, args).is_some_and(|o| o.status.success())
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    })
}

fn wait_for(child: &mut std::process::Child, limit: Duration) -> Option<bool> {
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn lines_of(out: &[u8], err: &[u8]) -> Vec<String> {
    let text = format!("{}{}", String::from_utf8_lossy(out), String::from_utf8_lossy(err));
    crate::git::clean_lines(&text)
}

pub fn write_git(dir: &Path, args: &[&str], limit: Duration) -> Ran {
    let spawned = base(dir, args)
        .env("GIT_EDITOR", "true")
        .env("GIT_SEQUENCE_EDITOR", "true")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => return Ran { ok: false, lines: vec![e.to_string()] },
    };
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let finished = wait_for(&mut child, limit);
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let mut lines = lines_of(&out, &err);
    if finished.is_none() {
        lines.push(format!("git {} took too long and was stopped", args.first().unwrap_or(&"")));
    }
    Ran { ok: finished == Some(true), lines }
}

pub fn run_plain(program: &str, args: &[String]) -> Ran {
    match Command::new(program).args(args).stdin(Stdio::null()).output() {
        Ok(out) => Ran { ok: out.status.success(), lines: lines_of(&out.stdout, &out.stderr) },
        Err(e) => Ran { ok: false, lines: vec![format!("cannot run {program}: {e}")] },
    }
}

pub fn done(op: Op, id: Option<RowId>, ran: Ran) -> Done {
    Done { op, id, ok: ran.ok, refused: false, can_force: false, output: ran.lines }
}

pub fn refused(op: Op, id: Option<RowId>, text: String, can_force: bool) -> Done {
    Done { op, id, ok: false, refused: true, can_force, output: vec![text] }
}
