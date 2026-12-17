use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::types::{Done, Op, RowId};

pub const WRITE_LIMIT: Duration = Duration::from_secs(180);
const PIPE_GRACE: Duration = Duration::from_millis(1500);

pub struct Ran {
    pub ok: bool,
    pub lines: Vec<String>,
}

fn base(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
    quiet(cmd, args)
}

fn quiet(mut cmd: Command, args: &[&str]) -> Command {
    cmd.arg("--literal-pathspecs").args(args);
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    cmd
}

fn read_base(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = quiet(crate::git::read_cmd(dir), args);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

pub fn read_git(dir: &Path, args: &[&str]) -> Option<Output> {
    read_base(dir, args).output().ok()
}

pub fn read_capped(dir: &Path, args: &[&str], max: usize) -> Option<(Vec<u8>, bool)> {
    let mut cmd = read_base(dir, args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let mut buf = Vec::new();
    let _ = pipe.by_ref().take(max as u64 + 1).read_to_end(&mut buf);
    let cut = buf.len() > max;
    buf.truncate(max);
    if cut {
        let _ = child.kill();
    }
    drop(pipe);
    let _ = child.wait();
    Some((buf, cut))
}

pub fn read_text(dir: &Path, args: &[&str]) -> Option<String> {
    let out = read_git(dir, args)?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn read_ok(dir: &Path, args: &[&str]) -> bool {
    read_git(dir, args).is_some_and(|o| o.status.success())
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 || tx.send(chunk[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    rx
}

fn collect(rx: &Receiver<Vec<u8>>, end: Instant) -> Vec<u8> {
    let mut buf = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        buf.extend(chunk);
    }
    buf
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

fn last_piece(line: &str) -> &str {
    line.rsplit('\r').find(|p| !p.is_empty()).unwrap_or("")
}

fn lines_of(out: &[u8], err: &[u8]) -> Vec<String> {
    let text = format!("{}{}", String::from_utf8_lossy(out), String::from_utf8_lossy(err));
    let plain: Vec<&str> = text.lines().map(last_piece).collect();
    crate::git::clean_lines(&plain.join("\n"))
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
    let end = Instant::now() + PIPE_GRACE;
    let (out, err) = (collect(&out, end), collect(&err, end));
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
    refused_lines(op, id, vec![text], can_force)
}

pub fn refused_lines(op: Op, id: Option<RowId>, output: Vec<String>, can_force: bool) -> Done {
    Done { op, id, ok: false, refused: true, can_force, output }
}
