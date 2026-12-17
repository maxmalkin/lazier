mod agent;
mod app;
mod event;
mod git;
mod install;
mod json;
mod keys;
mod slop;
mod tree;
mod ui;

use agent::State;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  lazier [--mode base|slop] [--base <branch>] [path]
  lazier hook <agent>
  lazier hook install <agent> [--file <path>]
  lazier report [--agent <name>] <state> [message]
  lazier run -- <cmd> [args...]
agents: claude, codex, gemini
states: working, waiting, done, error, exited
--base works only with --mode slop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Base,
    Slop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub mode: Mode,
    pub base: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Open(Args),
    Help,
    Ignore,
    Hook(String),
    HookInstall { agent: String, file: Option<String> },
    Report { agent: String, state: State, msg: Option<String> },
    Run(Vec<String>),
}

fn flag_value(
    arg: &str,
    name: &str,
    rest: &mut std::slice::Iter<String>,
) -> Result<Option<String>, String> {
    if arg == name {
        return rest.next().cloned().map(Some).ok_or(format!("{name} needs a value"));
    }
    Ok(arg.strip_prefix(&format!("{name}=")).map(str::to_string))
}

fn parse_mode(text: &str) -> Result<Mode, String> {
    match text {
        "base" => Ok(Mode::Base),
        "slop" => Ok(Mode::Slop),
        other => Err(format!("unknown mode '{other}'")),
    }
}

fn parse_open(args: &[String]) -> Result<Args, String> {
    let mut out = Args { mode: Mode::Base, base: None, path: None };
    let mut rest = args.iter();
    let mut flags = true;
    while let Some(arg) = rest.next() {
        if flags && arg == "--" {
            flags = false;
        } else if flags && let Some(v) = flag_value(arg, "--mode", &mut rest)? {
            out.mode = parse_mode(&v)?;
        } else if flags && let Some(v) = flag_value(arg, "--base", &mut rest)? {
            if v.is_empty() {
                return Err("--base needs a value".to_string());
            }
            out.base = Some(v);
        } else if flags && arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("unknown option '{arg}'"));
        } else if out.path.replace(arg.clone()).is_some() {
            return Err("only one path is allowed".to_string());
        }
    }
    if out.base.is_some() && out.mode != Mode::Slop {
        return Err("--base works only with --mode slop".to_string());
    }
    Ok(out)
}

fn check_agent(agent: &str) -> Result<String, String> {
    if agent::AGENTS.contains(&agent) {
        return Ok(agent.to_string());
    }
    Err(format!("unknown agent '{agent}'; supported: {}", agent::AGENTS.join(", ")))
}

fn parse_hook(rest: &[String]) -> Result<Cmd, String> {
    match rest {
        [first, tail @ ..] if first == "install" => parse_install(tail),
        [name] if agent::AGENTS.contains(&name.as_str()) => Ok(Cmd::Hook(name.clone())),
        _ => Ok(Cmd::Ignore),
    }
}

fn parse_install(rest: &[String]) -> Result<Cmd, String> {
    let (name, tail) = rest.split_first().ok_or("hook install needs an agent")?;
    let agent = check_agent(name)?;
    match tail {
        [] => Ok(Cmd::HookInstall { agent, file: None }),
        [flag, file] if flag == "--file" && !file.is_empty() => {
            Ok(Cmd::HookInstall { agent, file: Some(file.clone()) })
        }
        _ => Err("hook install takes an agent and an optional --file <path>".to_string()),
    }
}

fn parse_report(rest: &[String]) -> Result<Cmd, String> {
    let mut agent = "agent".to_string();
    let mut rest = rest.iter();
    let mut first = rest.next();
    if let Some(arg) = first
        && let Some(v) = flag_value(arg, "--agent", &mut rest)?
    {
        agent = Some(v).filter(|a| !a.is_empty()).ok_or("--agent needs a name")?;
        first = rest.next();
    }
    let word = first.ok_or("report needs a state")?;
    let state = State::parse(word)
        .ok_or(format!("unknown state '{word}'; use working, waiting, done, error or exited"))?;
    let msg = rest.map(String::as_str).collect::<Vec<_>>().join(" ");
    Ok(Cmd::Report { agent, state, msg: Some(msg).filter(|m| !m.trim().is_empty()) })
}

fn parse_run(rest: &[String]) -> Result<Cmd, String> {
    match rest {
        [dash, cmd @ ..] if dash == "--" && !cmd.is_empty() => Ok(Cmd::Run(cmd.to_vec())),
        _ => Err("run needs: -- <cmd> [args...]".to_string()),
    }
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    match args.split_first() {
        Some((first, rest)) if first == "hook" => parse_hook(rest),
        Some((first, rest)) if first == "report" => parse_report(rest),
        Some((first, rest)) if first == "run" => parse_run(rest),
        Some((first, _)) if first == "--help" || first == "-h" => Ok(Cmd::Help),
        _ => parse_open(args).map(Cmd::Open),
    }
}

fn hook_install(agent: &str, file: Option<&str>) -> ExitCode {
    let found = file.map(PathBuf::from).or_else(|| install::real_settings_path(agent));
    let Some(path) = found else {
        eprintln!("lazier: cannot find the home folder; use --file <path>");
        return ExitCode::FAILURE;
    };
    let command = install::hook_command(agent);
    match install::install(agent, &path, &command) {
        Ok(outcome) => {
            print_install(agent, &path, outcome);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("lazier: {e}");
            eprintln!("nothing was written. Add this to {} by hand:", path.display());
            print!("{}", install::hooks_json(agent, &command));
            ExitCode::FAILURE
        }
    }
}

fn print_install(agent: &str, path: &std::path::Path, outcome: install::Outcome) {
    let notes = match outcome {
        install::Outcome::Added { events, notes } => {
            events.iter().for_each(|e| println!("added {e}"));
            notes
        }
        install::Outcome::Already { notes } => {
            println!("already installed");
            notes
        }
    };
    notes.iter().for_each(|n| println!("{n}"));
    println!("settings: {}", path.display());
    if let Some(note) = install::after_note(agent) {
        println!("{note}");
    }
}

fn open(args: &Args) -> anyhow::Result<ExitCode> {
    if let Some(dir) = &args.path {
        std::env::set_current_dir(dir)?;
    }
    if args.mode == Mode::Slop {
        if !slop::git_found() {
            eprintln!("lazier: git was not found in PATH");
            return Ok(ExitCode::from(1));
        }
        ratatui::run(|terminal| slop::run(terminal, args.base.as_deref()))?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut app = app::App::new();
    ratatui::run(|terminal| app.run(terminal))?;
    Ok(ExitCode::SUCCESS)
}

fn run_command(cmd: Cmd) -> anyhow::Result<ExitCode> {
    Ok(match cmd {
        Cmd::Open(args) => return open(&args),
        Cmd::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Cmd::Ignore => ExitCode::SUCCESS,
        Cmd::Hook(name) => {
            std::panic::set_hook(Box::new(|_| {}));
            let _ = std::panic::catch_unwind(|| agent::hook(&name));
            ExitCode::SUCCESS
        }
        Cmd::HookInstall { agent, file } => hook_install(&agent, file.as_deref()),
        Cmd::Report { agent, state, msg } => match agent::report(&agent, state, msg.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("lazier: {e}");
                ExitCode::FAILURE
            }
        },
        Cmd::Run(cmd) => std::process::exit(agent::run(&cmd)),
    })
}

fn main() -> anyhow::Result<ExitCode> {
    let args: Vec<String> = std::env::args().collect();
    // Git calls this program as the sequence editor of an interactive
    // rebase. Copy the prepared todo list over the file that git made, then
    // exit. No terminal user interface starts.
    if args.get(1).map(String::as_str) == Some("--seq-editor") {
        std::fs::copy(&args[2], &args[3])?;
        return Ok(ExitCode::SUCCESS);
    }
    match parse(&args[1..]) {
        Ok(cmd) => run_command(cmd),
        Err(msg) => {
            eprintln!("lazier: {msg}\n{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Cmd, String> {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse(&owned)
    }

    fn open_args(mode: Mode, base: Option<&str>, path: Option<&str>) -> Cmd {
        Cmd::Open(Args { mode, base: base.map(str::to_string), path: path.map(str::to_string) })
    }

    #[test]
    fn plain_start_stays_as_it_was() {
        assert_eq!(p(&[]), Ok(open_args(Mode::Base, None, None)));
        assert_eq!(p(&["/repo"]), Ok(open_args(Mode::Base, None, Some("/repo"))));
        assert_eq!(p(&["--mode", "base", "/repo"]), Ok(open_args(Mode::Base, None, Some("/repo"))));
        assert_eq!(p(&["--mode=base"]), Ok(open_args(Mode::Base, None, None)));
    }

    #[test]
    fn slop_mode_takes_a_base_and_a_path() {
        assert_eq!(p(&["--mode", "slop"]), Ok(open_args(Mode::Slop, None, None)));
        let want = open_args(Mode::Slop, Some("dev"), Some("/repo"));
        assert_eq!(p(&["--mode", "slop", "--base", "dev", "/repo"]), Ok(want));
        let want = open_args(Mode::Slop, Some("dev"), Some("/repo"));
        assert_eq!(p(&["/repo", "--base=dev", "--mode=slop"]), Ok(want));
        assert_eq!(p(&["--", "--odd"]), Ok(open_args(Mode::Base, None, Some("--odd"))));
    }

    #[test]
    fn bad_start_arguments_are_errors() {
        let bad: [&[&str]; 9] = [
            &["--mode"],
            &["--mode", "fast"],
            &["--mode=Slop"],
            &["--base", "dev"],
            &["--mode", "base", "--base", "dev"],
            &["--mode", "slop", "--base"],
            &["--mode", "slop", "--base="],
            &["--wat"],
            &["a", "b"],
        ];
        for args in bad {
            assert!(p(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn help_and_hook_commands() {
        assert_eq!(p(&["--help"]), Ok(Cmd::Help));
        assert_eq!(p(&["hook", "claude"]), Ok(Cmd::Hook("claude".into())));
        assert_eq!(p(&["hook", "codex"]), Ok(Cmd::Hook("codex".into())));
        let want = Cmd::HookInstall { agent: "gemini".into(), file: None };
        assert_eq!(p(&["hook", "install", "gemini"]), Ok(want));
        let want = Cmd::HookInstall { agent: "claude".into(), file: Some("/t/s.json".into()) };
        assert_eq!(p(&["hook", "install", "claude", "--file", "/t/s.json"]), Ok(want));
    }

    #[test]
    fn bad_hook_install_commands_are_errors() {
        let bad: [&[&str]; 5] = [
            &["hook", "install"],
            &["hook", "install", "nobody"],
            &["hook", "install", "claude", "--file"],
            &["hook", "install", "claude", "x"],
            &["hook", "install", "claude", "--file", "a", "b"],
        ];
        for args in bad {
            assert!(p(args).is_err(), "{args:?}");
        }
        let err = p(&["hook", "install", "nobody"]).unwrap_err();
        assert!(err.contains("claude, codex, gemini"), "{err}");
    }

    #[test]
    fn a_bad_hook_call_is_ignored_and_never_an_error() {
        let odd: [&[&str]; 5] = [
            &["hook"],
            &["hook", "nobody"],
            &["hook", "claude", "extra"],
            &["hook", "Claude"],
            &["hook", "--x"],
        ];
        for args in odd {
            assert_eq!(p(args), Ok(Cmd::Ignore), "{args:?}");
        }
    }

    #[test]
    fn report_arguments() {
        let want = Cmd::Report { agent: "agent".into(), state: State::Waiting, msg: None };
        assert_eq!(p(&["report", "waiting"]), Ok(want));
        let want = Cmd::Report {
            agent: "agent".into(),
            state: State::Done,
            msg: Some("all good now".into()),
        };
        assert_eq!(p(&["report", "done", "all", "good", "now"]), Ok(want));
        let want = Cmd::Report {
            agent: "aider".into(),
            state: State::Error,
            msg: Some("tests fail".into()),
        };
        assert_eq!(
            p(&["report", "--agent", "aider", "error", "tests fail"]),
            Ok(Cmd::Report {
                agent: "aider".into(),
                state: State::Error,
                msg: Some("tests fail".into())
            })
        );
        assert_eq!(p(&["report", "--agent=aider", "error", "tests fail"]), Ok(want));
    }

    #[test]
    fn report_argument_errors() {
        let bad: [&[&str]; 6] = [
            &["report"],
            &["report", "sleepy"],
            &["report", "--agent"],
            &["report", "--agent", "x"],
            &["report", "--agent=", "done"],
            &["report", "Done"],
        ];
        for args in bad {
            assert!(p(args).is_err(), "{args:?}");
        }
        assert!(
            p(&["report", "sleepy"])
                .unwrap_err()
                .contains("working, waiting, done, error or exited")
        );
    }

    #[test]
    fn run_arguments() {
        let want = Cmd::Run(vec!["claude".into(), "-p".into(), "hi".into()]);
        assert_eq!(p(&["run", "--", "claude", "-p", "hi"]), Ok(want));
        assert!(p(&["run"]).is_err());
        assert!(p(&["run", "--"]).is_err());
        assert!(p(&["run", "claude"]).is_err());
    }
}
