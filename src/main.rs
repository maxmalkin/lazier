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
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  lazier [--slop] [path]
  lazier hook <agent>
  lazier hook install <agent> [--file <path>]
  lazier report [--agent <name>] <state> [message]
  lazier run -- <cmd> [args...]
agents: claude, codex, gemini
states: working, waiting, done, error, exited";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub slop: bool,
    pub path: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Open(Args),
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

fn unknown_option(arg: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "unknown option '{arg}' in lazier {version}\n\
         If the option is newer than that, update: cargo install --locked lazier"
    )
}

fn folder_error(dir: &str, e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::NotFound => format!("there is no folder '{dir}'"),
        ErrorKind::NotADirectory => format!("'{dir}' is not a folder"),
        _ => format!("cannot open '{dir}': {e}"),
    }
}

fn parse_open(args: &[String]) -> Result<Args, String> {
    let mut out = Args { slop: false, path: None };
    for arg in args {
        if arg == "--slop" {
            out.slop = true;
        } else if arg.starts_with('-') {
            return Err(unknown_option(arg));
        } else if out.path.replace(arg.clone()).is_some() {
            return Err("only one path is allowed".to_string());
        }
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
    match outcome {
        install::Outcome::Added { events, updated } => {
            events.iter().for_each(|e| println!("added {e}"));
            updated.iter().for_each(|u| println!("{u}"));
        }
        install::Outcome::Already => println!("already installed"),
    }
    println!("settings: {}", path.display());
    if let Some(note) = install::after_note(agent) {
        println!("{note}");
    }
}

fn open(args: &Args) -> anyhow::Result<ExitCode> {
    if let Some(dir) = &args.path
        && let Err(e) = std::env::set_current_dir(dir)
    {
        eprintln!("lazier: {}", folder_error(dir, &e));
        return Ok(ExitCode::FAILURE);
    }
    if args.slop {
        if !slop::git_found() {
            eprintln!("lazier: git was not found in PATH");
            return Ok(ExitCode::from(1));
        }
        ratatui::run(slop::run)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut app = app::App::new();
    ratatui::run(|terminal| app.run(terminal))?;
    Ok(ExitCode::SUCCESS)
}

fn run_command(cmd: Cmd) -> anyhow::Result<ExitCode> {
    Ok(match cmd {
        Cmd::Open(args) => return open(&args),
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

    fn open_args(slop: bool, path: Option<&str>) -> Cmd {
        Cmd::Open(Args { slop, path: path.map(str::to_string) })
    }

    #[test]
    fn plain_start_stays_as_it_was() {
        assert_eq!(p(&[]), Ok(open_args(false, None)));
        assert_eq!(p(&["/repo"]), Ok(open_args(false, Some("/repo"))));
    }

    #[test]
    fn slop_flag_takes_a_path_before_or_after() {
        assert_eq!(p(&["--slop"]), Ok(open_args(true, None)));
        assert_eq!(p(&["--slop", "/repo"]), Ok(open_args(true, Some("/repo"))));
        assert_eq!(p(&["/repo", "--slop"]), Ok(open_args(true, Some("/repo"))));
    }

    #[test]
    fn every_other_start_argument_is_refused() {
        let bad: [&[&str]; 14] = [
            &["--mode", "slop"],
            &["--mode=slop"],
            &["--mode"],
            &["--mode", "base"],
            &["--base", "dev"],
            &["--base=dev"],
            &["--slop", "--base", "dev"],
            &["--help"],
            &["-h"],
            &["--"],
            &["-"],
            &["--wat"],
            &["a", "b"],
            &["--slop", "a", "b"],
        ];
        for args in bad {
            assert!(p(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn an_unknown_option_names_the_version_and_how_to_update() {
        let Err(text) = p(&["--new-thing"]) else { panic!("the option is known") };
        let first = format!("unknown option '--new-thing' in lazier {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(text.lines().next(), Some(first.as_str()));
        assert!(text.contains("cargo install --locked lazier"));
    }

    #[test]
    fn a_wrong_folder_is_named_in_the_error() {
        let gone = "/no/such/folder/lazier";
        let e = std::env::set_current_dir(gone).unwrap_err();
        assert_eq!(folder_error(gone, &e), format!("there is no folder '{gone}'"));
        let e = std::io::Error::from(ErrorKind::NotADirectory);
        assert_eq!(folder_error("notes.txt", &e), "'notes.txt' is not a folder");
        let e = std::io::Error::from(ErrorKind::PermissionDenied);
        assert!(folder_error("private", &e).starts_with("cannot open 'private': "));
    }

    #[test]
    fn hook_commands() {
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
