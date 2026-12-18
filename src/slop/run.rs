use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;
use ratatui::layout::Rect;
use ratatui::{DefaultTerminal, Terminal};

use super::model::{AgentRead, Env, Model, Out};
use super::time::Marks;
use super::view;
use crate::agent;
use crate::app::App;
use crate::event::{self, Msg};
use crate::git::slop::{Engine, RowId};

struct Job {
    id: RowId,
    epoch: u64,
    path: PathBuf,
    offset: u64,
}

fn spawn_reader(tx: Sender<Msg>) -> Sender<Job> {
    let (jobs, rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        for job in rx {
            let (events, offset) = agent::read_new(&job.path, job.offset);
            let read = AgentRead { id: job.id, epoch: job.epoch, from: job.offset, events, offset };
            if tx.send(Msg::SlopAgent(read)).is_err() {
                break;
            }
        }
    });
    jobs
}

pub fn clock() -> (u64, u64) {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (d.as_secs(), u64::from(d.subsec_millis()))
}

pub fn wait_for(secs: u64, sub_ms: u64) -> Duration {
    Duration::from_millis((secs * 1000).saturating_sub(sub_ms) + 15)
}

pub fn git_found() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn mouse_off(out: &mut impl Write) -> std::io::Result<()> {
    execute!(out, DisableMouseCapture)
}

fn mouse_off_on_panic() {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = mouse_off(&mut std::io::stdout());
        old(info);
    }));
}

pub fn run(terminal: &mut DefaultTerminal) -> Result<()> {
    mouse_off_on_panic();
    let (tx, rx) = mpsc::channel();
    let cwd = std::env::current_dir()?;
    let engine = Engine::start(tx.clone(), &cwd, None)?;
    let pause = Arc::new(AtomicBool::new(false));
    event::spawn_input(tx.clone(), pause.clone());
    execute!(std::io::stdout(), EnableMouseCapture)?;
    let result = session(terminal, engine, &tx, &rx, &pause);
    let _ = mouse_off(&mut std::io::stdout());
    result
}

struct Live {
    engine: Option<Engine>,
    reader: Sender<Job>,
}

fn session(
    terminal: &mut DefaultTerminal,
    engine: Engine,
    tx: &Sender<Msg>,
    rx: &Receiver<Msg>,
    pause: &Arc<AtomicBool>,
) -> Result<()> {
    let info = engine.info().clone();
    let mut model = Model::new(info.root, info.base, Env::real());
    let mut live = Live { engine: Some(engine), reader: spawn_reader(tx.clone()) };
    let mut marks = Marks::default();
    let mut dirty = true;
    loop {
        let (now, sub) = clock();
        prepare(terminal, &mut model, now)?;
        let full = flush(&mut model, &live);
        ring(&mut model);
        if model.quit {
            return Ok(());
        }
        if let Some(path) = full {
            full_lazier(terminal, tx, rx, pause, &mut live, &mut model, path)?;
            dirty = true;
            continue;
        }
        if dirty {
            marks = draw(terminal, &mut model)?;
            model.arm();
        }
        let msg = match marks.next(now) {
            None => rx.recv()?,
            Some(secs) => match rx.recv_timeout(wait_for(secs, sub)) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    dirty = true;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            },
        };
        dirty = absorb(&mut model, msg, rx);
    }
}

pub fn absorb(model: &mut Model, first: Msg, rx: &Receiver<Msg>) -> bool {
    model.now = clock().0;
    let mut changed = model.update(first);
    while !model.quit && !model.out.iter().any(|o| matches!(o, Out::Full(_))) {
        let Ok(msg) = rx.try_recv() else { break };
        model.now = clock().0;
        changed |= model.update(msg);
    }
    changed
}

pub fn repaint<B: Backend>(terminal: &mut Terminal<B>) -> Result<(), B::Error> {
    let size = terminal.size()?;
    terminal.resize(Rect::new(0, 0, size.width, size.height))
}

pub fn prepare<B: Backend>(
    terminal: &Terminal<B>,
    model: &mut Model,
    now: u64,
) -> Result<(), B::Error> {
    let size = terminal.size()?;
    model.area = Rect::new(0, 0, size.width, size.height);
    model.tick(now);
    model.sync();
    Ok(())
}

fn draw(terminal: &mut DefaultTerminal, model: &mut Model) -> Result<Marks> {
    let size = terminal.size()?;
    model.area = Rect::new(0, 0, size.width, size.height);
    let marks = Marks::default();
    terminal.draw(|f| view::render(f, model, &marks))?;
    Ok(marks)
}

fn flush(model: &mut Model, live: &Live) -> Option<PathBuf> {
    let mut full = None;
    for out in std::mem::take(&mut model.out) {
        match out {
            Out::Req(req) => {
                if let Some(engine) = &live.engine {
                    engine.send(req);
                }
            }
            Out::Read { id, epoch, path, offset } => {
                let _ = live.reader.send(Job { id, epoch, path, offset });
            }
            Out::Full(path) => {
                full.get_or_insert(path);
            }
        }
    }
    full
}

fn ring(model: &mut Model) {
    if std::mem::take(&mut model.bell) {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x07");
        let _ = out.flush();
    }
}

fn full_lazier(
    terminal: &mut DefaultTerminal,
    tx: &Sender<Msg>,
    rx: &Receiver<Msg>,
    pause: &Arc<AtomicBool>,
    live: &mut Live,
    model: &mut Model,
    path: PathBuf,
) -> Result<()> {
    live.engine = None;
    let cwd = std::env::current_dir().ok();
    let mut app = App::new();
    app.start_at(path, pause.clone());
    let ran = app.run_on(terminal, tx.clone(), rx);
    drop(app);
    if let Some(dir) = cwd {
        let _ = std::env::set_current_dir(dir);
    }
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    let _ = repaint(terminal);
    if let Err(e) = ran {
        model.say(false, e.to_string());
    }
    model.engine_restarted();
    let _ = draw(terminal, model);
    let root: &Path = &model.root;
    live.engine = Some(Engine::start(tx.clone(), root, Some(&model.base.name))?);
    Ok(())
}
