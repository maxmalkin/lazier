use crate::agent::hook_events;
use crate::json::{Json, Kind, Node};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Added { events: Vec<&'static str>, updated: Vec<String> },
    Already {},
}

struct Edit {
    start: usize,
    end: usize,
    text: String,
}

struct Plan {
    edits: Vec<Edit>,
    added: Vec<&'static str>,
    updated: Vec<(&'static str, String)>,
}

type Piece = (Option<String>, Json);

pub fn quote_path(path: &str, windows: bool) -> String {
    let path = if windows { path.replace('\\', "/") } else { path.to_string() };
    format!("'{}'", path.replace('\'', "'\\''"))
}

pub fn command_for(exe: &Path, agent: &str) -> String {
    let quoted = quote_path(&exe.to_string_lossy(), cfg!(windows));
    format!("{quoted} hook {agent}")
}

fn unquote_path(text: &str) -> String {
    let text = text.trim();
    match text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        Some(inner) => inner.replace("'\\''", "'"),
        None => text.trim_matches('"').to_string(),
    }
}

pub fn hook_command(agent: &str) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lazier"));
    command_for(&exe, agent)
}

pub fn settings_path(agent: &str, get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || var("HOME").or_else(|| var("USERPROFILE"));
    match agent {
        "claude" => {
            let dir = var("CLAUDE_CONFIG_DIR").or_else(|| home().map(|h| h.join(".claude")));
            dir.map(|d| d.join("settings.json"))
        }
        "codex" => {
            let dir = var("CODEX_HOME").or_else(|| home().map(|h| h.join(".codex")));
            dir.map(|d| d.join("hooks.json"))
        }
        "gemini" => home().map(|h| h.join(".gemini").join("settings.json")),
        _ => None,
    }
}

pub fn real_settings_path(agent: &str) -> Option<PathBuf> {
    settings_path(agent, &|k| std::env::var(k).ok())
}

pub fn after_note(agent: &str) -> Option<&'static str> {
    match agent {
        "codex" => Some("Codex asks you to trust new hooks. Run /hooks in Codex to review them."),
        _ => None,
    }
}

fn entry_json(command: &str) -> Json {
    let hook = Json::Obj(vec![
        ("type".to_string(), Json::Str("command".to_string())),
        ("command".to_string(), Json::Str(command.to_string())),
    ]);
    Json::Obj(vec![("hooks".to_string(), Json::Arr(vec![hook]))])
}

fn events_json(agent: &str, command: &str) -> Vec<(String, Json)> {
    let entry = entry_json(command);
    hook_events(agent).iter().map(|e| (e.to_string(), Json::Arr(vec![entry.clone()]))).collect()
}

fn pretty(v: &Json, base: &str) -> String {
    let inner = format!("{base}  ");
    match v {
        Json::Obj(items) if !items.is_empty() => {
            let parts: Vec<String> = items
                .iter()
                .map(|(k, x)| format!("{inner}{}: {}", Json::Str(k.clone()), pretty(x, &inner)))
                .collect();
            format!("{{\n{}\n{base}}}", parts.join(",\n"))
        }
        Json::Arr(items) if !items.is_empty() => {
            let parts: Vec<String> =
                items.iter().map(|x| format!("{inner}{}", pretty(x, &inner))).collect();
            format!("[\n{}\n{base}]", parts.join(",\n"))
        }
        _ => v.to_string(),
    }
}

pub fn hooks_json(agent: &str, command: &str) -> String {
    let hooks = Json::Obj(events_json(agent, command));
    let root = Json::Obj(vec![("hooks".to_string(), hooks)]);
    format!("{}\n", pretty(&root, ""))
}

pub fn claude_hooks_json() -> String {
    hooks_json("claude", &hook_command("claude"))
}

fn program_of(cmd: &str, agent: &str) -> Option<String> {
    let head = cmd.trim().strip_suffix(&format!(" hook {agent}"))?;
    Some(unquote_path(head))
}

fn is_ours(cmd: &str, agent: &str, command: &str) -> bool {
    let Some(program) = program_of(cmd, agent) else {
        return false;
    };
    let named = Path::new(&program).file_stem().is_some_and(|s| s == "lazier");
    named || program_of(command, agent).is_some_and(|p| p == program)
}

struct Found {
    program: String,
    start: usize,
    end: usize,
}

fn array_items<'a>(node: &'a Node, what: &str) -> Result<&'a [Node], String> {
    match &node.kind {
        Kind::Arr(items) => Ok(items),
        _ => Err(format!("{what} is not a list")),
    }
}

fn found_commands(
    event: &str,
    node: &Node,
    agent: &str,
    command: &str,
) -> Result<Vec<Found>, String> {
    let mut found = Vec::new();
    for entry in array_items(node, &format!("\"{event}\""))? {
        if !matches!(entry.kind, Kind::Obj(_)) {
            return Err(format!("an entry of \"{event}\" is not an object"));
        }
        let Some(hooks) = entry.member("hooks") else {
            continue;
        };
        for hook in array_items(hooks, &format!("\"hooks\" in an entry of \"{event}\""))? {
            let Some(node) = hook.member("command") else {
                continue;
            };
            let program = node.as_str().filter(|c| is_ours(c, agent, command));
            if let Some(program) = program.and_then(|c| program_of(c, agent)) {
                found.push(Found { program, start: node.start, end: node.end });
            }
        }
    }
    Ok(found)
}

fn lead_ws(text: &str, pos: usize) -> &str {
    let head = &text[..pos];
    &head[head.trim_end_matches([' ', '\t', '\n', '\r']).len()..]
}

fn line_indent(text: &str, pos: usize) -> &str {
    let head = &text[..pos];
    let line = &head[head.rfind('\n').map_or(0, |i| i + 1)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn render_piece(piece: &Piece, base: Option<&str>) -> String {
    let value = match base {
        Some(b) => pretty(&piece.1, b),
        None => piece.1.to_string(),
    };
    match &piece.0 {
        Some(k) if base.is_some() => format!("{}: {value}", Json::Str(k.clone())),
        Some(k) => format!("{}:{value}", Json::Str(k.clone())),
        None => value,
    }
}

fn insert(text: &str, container: &Node, last: Option<(usize, usize)>, pieces: &[Piece]) -> Edit {
    if let Some((first, end)) = last {
        let sep = lead_ws(text, first);
        let base = sep.rfind('\n').map(|i| &sep[i + 1..]);
        let body: String =
            pieces.iter().map(|p| format!(",{sep}{}", render_piece(p, base))).collect();
        return Edit { start: end, end, text: body };
    }
    let outer = line_indent(text, container.start);
    let inner = format!("{outer}  ");
    let multi = text.contains('\n');
    let base = multi.then_some(inner.as_str());
    let parts: Vec<String> = pieces.iter().map(|p| render_piece(p, base)).collect();
    let body = if multi {
        format!("\n{inner}{}\n{outer}", parts.join(&format!(",\n{inner}")))
    } else {
        parts.join(",")
    };
    Edit { start: container.start + 1, end: container.end - 1, text: body }
}

fn last_member(node: &Node) -> Option<(usize, usize)> {
    match &node.kind {
        Kind::Obj(items) => items.last().map(|m| (m.key_start, m.value.end)),
        Kind::Arr(items) => items.last().map(|n| (n.start, n.end)),
        Kind::Leaf(_) => None,
    }
}

fn plan_events(text: &str, hooks: &Node, agent: &str, command: &str) -> Result<Plan, String> {
    let Kind::Obj(_) = &hooks.kind else {
        return Err("\"hooks\" is not an object".to_string());
    };
    let entry = entry_json(command);
    let mine = program_of(command, agent).unwrap_or_default();
    let new_command = Json::Str(command.to_string()).to_string();
    let mut plan = Plan { edits: Vec::new(), added: Vec::new(), updated: Vec::new() };
    let mut new_members: Vec<Piece> = Vec::new();
    for &event in hook_events(agent) {
        let Some(node) = hooks.member(event) else {
            new_members.push((Some(event.to_string()), Json::Arr(vec![entry.clone()])));
            plan.added.push(event);
            continue;
        };
        let found = found_commands(event, node, agent, command)?;
        if found.is_empty() {
            let items = last_member(node);
            plan.edits.push(insert(text, node, items, &[(None, entry.clone())]));
            plan.added.push(event);
        }
        for old in found.iter().filter(|f| f.program != mine) {
            plan.edits.push(Edit { start: old.start, end: old.end, text: new_command.clone() });
            plan.updated.push((event, format!("{event}: updated {} -> {mine}", old.program)));
        }
    }
    if !new_members.is_empty() {
        plan.edits.push(insert(text, hooks, last_member(hooks), &new_members));
    }
    Ok(plan)
}

fn repeated_key(node: &Node) -> Option<&str> {
    let Kind::Obj(items) = &node.kind else {
        return None;
    };
    let dup = |i: usize, m: &crate::json::Member| items[..i].iter().any(|p| p.key == m.key);
    items.iter().enumerate().find(|(i, m)| dup(*i, m)).map(|(_, m)| m.key.as_str())
}

fn plan(text: &str, agent: &str, command: &str) -> Result<Plan, String> {
    let root = Node::parse(text).map_err(|e| format!("the file does not parse as JSON: {e}"))?;
    if !matches!(root.kind, Kind::Obj(_)) {
        return Err("the top level of the file is not a JSON object".to_string());
    }
    if let Some(key) = repeated_key(&root) {
        return Err(format!("the key \"{key}\" appears twice at the top level"));
    }
    if let Some(key) = root.member("hooks").and_then(repeated_key) {
        return Err(format!("the key \"{key}\" appears twice inside \"hooks\""));
    }
    match root.member("hooks") {
        Some(hooks) => plan_events(text, hooks, agent, command),
        None => {
            let hooks = Json::Obj(events_json(agent, command));
            let piece = (Some("hooks".to_string()), hooks);
            let edit = insert(text, &root, last_member(&root), &[piece]);
            Ok(Plan { edits: vec![edit], added: hook_events(agent).to_vec(), updated: Vec::new() })
        }
    }
}

fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut out = text.to_string();
    for e in edits {
        out.replace_range(e.start..e.end, &e.text);
    }
    out
}

fn read_existing(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{} is not valid UTF-8", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn tmp_path(path: &Path) -> PathBuf {
    sibling(path, &format!(".lazier-tmp-{}", std::process::id()))
}

fn create_tmp(tmp: &Path, mode: Option<u32>) -> io::Result<fs::File> {
    let _ = fs::remove_file(tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    options.open(tmp)
}

fn file_mode(meta: &fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn write_safely(path: &Path, text: &str) -> Result<(), String> {
    let fail = |what: &str, e: io::Error| format!("cannot {what} {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| fail("create the folder of", e))?;
    }
    let old = fs::metadata(path).ok();
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(format!(
            "{} is read-only; make it writable or edit it by hand",
            path.display()
        ));
    }
    let bak = sibling(path, ".lazier-bak");
    if old.is_some() && !bak.exists() {
        fs::copy(path, &bak).map_err(|e| fail("back up", e))?;
    }
    let tmp = tmp_path(path);
    let mut file =
        create_tmp(&tmp, old.as_ref().and_then(file_mode)).map_err(|e| fail("write", e))?;
    file.write_all(text.as_bytes()).map_err(|e| fail("write", e))?;
    drop(file);
    if let Some(meta) = &old {
        let _ = fs::set_permissions(&tmp, meta.permissions());
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        fail("replace", e)
    })
}

fn blank(text: &Option<String>) -> bool {
    text.as_deref().is_none_or(|t| t.trim().is_empty())
}

pub fn missing_events(
    agent: &str,
    path: &Path,
    command: &str,
) -> Result<Vec<&'static str>, String> {
    let old = read_existing(path)?;
    if blank(&old) {
        return Ok(hook_events(agent).to_vec());
    }
    let plan = plan(old.as_deref().unwrap_or(""), agent, command)?;
    let todo =
        |e: &&'static str| plan.added.contains(e) || plan.updated.iter().any(|(u, _)| u == e);
    Ok(hook_events(agent).iter().copied().filter(todo).collect())
}

pub fn install(agent: &str, path: &Path, command: &str) -> Result<Outcome, String> {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let old = read_existing(&path)?;
    let (text, events, updated) = if blank(&old) {
        (hooks_json(agent, command), hook_events(agent).to_vec(), Vec::new())
    } else {
        let old_text = old.as_deref().unwrap_or("");
        let Plan { edits, added, updated } = plan(old_text, agent, command)?;
        if edits.is_empty() {
            return Ok(Outcome::Already {});
        }
        let lines = updated.into_iter().map(|(_, line)| line).collect();
        (apply(old_text, edits), added, lines)
    };
    Json::parse(&text).map_err(|e| format!("internal error, nothing written: {e}"))?;
    write_safely(&path, &text)?;
    Ok(Outcome::Added { events, updated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AGENTS;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);
    const CMD: &str = "/opt/bin/lazier hook claude";

    fn temp_dir(name: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("lazier-install-{}-{name}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_with(name: &str, text: &str) -> PathBuf {
        let path = temp_dir(name).join("settings.json");
        fs::write(&path, text).unwrap();
        path
    }

    fn events_of(outcome: &Outcome) -> Vec<&'static str> {
        match outcome {
            Outcome::Added { events, .. } => events.clone(),
            Outcome::Already {} => Vec::new(),
        }
    }

    fn commands_in(text: &str, event: &str) -> Vec<String> {
        let json = Json::parse(text).unwrap();
        let list = json.get("hooks").unwrap().get(event).unwrap().as_array().unwrap();
        let mut out = Vec::new();
        for entry in list {
            for hook in entry.get("hooks").unwrap().as_array().unwrap() {
                out.push(hook.str_at("command").unwrap().to_string());
            }
        }
        out
    }

    fn check_all_events(agent: &str, text: &str, command: &str) {
        for event in hook_events(agent) {
            assert!(commands_in(text, event).contains(&command.to_string()), "{event}");
        }
    }

    #[test]
    fn writes_a_new_file_and_its_folder() {
        let dir = temp_dir("new");
        let path = dir.join("deep").join("settings.json");
        let out = install("claude", &path, CMD).unwrap();
        assert_eq!(events_of(&out), hook_events("claude"));
        let text = fs::read_to_string(&path).unwrap();
        check_all_events("claude", &text, CMD);
        assert!(!sibling(&path, ".lazier-bak").exists());
        assert!(!tmp_path(&path).exists());
        assert_eq!(text, hooks_json("claude", CMD));
    }

    #[test]
    fn a_second_install_changes_nothing() {
        let path = file_with("twice", "{\n  \"theme\": \"dark\"\n}\n");
        install("claude", &path, CMD).unwrap();
        let after_first = fs::read(&path).unwrap();
        let out = install("claude", &path, CMD).unwrap();
        assert_eq!(out, Outcome::Already {});
        assert_eq!(fs::read(&path).unwrap(), after_first);
    }

    #[test]
    fn keeps_other_keys_numbers_and_order() {
        let old = "{\n  \"zeta\": 1.50,\n  \"alpha\": [1e3, 2.0, -0.0],\n  \"big\": 12345678901234567890,\n  \"s\": \"\\u00e9\\/x\",\n  \"permissions\": { \"allow\": [\"Bash(ls)\"] }\n}\n";
        let path = file_with("keep", old);
        install("claude", &path, CMD).unwrap();
        let new = fs::read_to_string(&path).unwrap();
        assert!(new.starts_with(old.trim_end_matches("\n}\n")));
        for part in [
            "1.50",
            "[1e3, 2.0, -0.0]",
            "12345678901234567890",
            "\"\\u00e9\\/x\"",
            "{ \"allow\": [\"Bash(ls)\"] }",
        ] {
            assert!(new.contains(part), "{part}");
        }
        assert!(new.find("zeta").unwrap() < new.find("alpha").unwrap());
        assert!(new.find("permissions").unwrap() < new.find("\"hooks\"").unwrap());
        assert_eq!(fs::read_to_string(sibling(&path, ".lazier-bak")).unwrap(), old);
        check_all_events("claude", &new, CMD);
        assert!(new.ends_with("}\n"));
    }

    #[test]
    fn adds_beside_other_hooks_without_touching_them() {
        let old = r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [{ "type": "command", "command": "other pre" }] }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "other stop", "timeout": 5.0 }] }
    ]
  },
  "tail": 7
}
"#;
        let path = file_with("beside", old);
        let out = install("claude", &path, CMD).unwrap();
        assert!(!events_of(&out).contains(&"PreToolUse"));
        let new = fs::read_to_string(&path).unwrap();
        assert!(new.contains(
            r#"{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "other pre" }] }"#
        ));
        assert!(new.contains(r#""timeout": 5.0"#));
        assert!(new.contains("\"tail\": 7"));
        assert_eq!(commands_in(&new, "PreToolUse"), vec!["other pre"]);
        assert_eq!(commands_in(&new, "Stop"), vec!["other stop", CMD]);
        check_all_events("claude", &new, CMD);
        let again = install("claude", &path, CMD).unwrap();
        assert_eq!(again, Outcome::Already {});
    }

    #[test]
    fn adds_only_the_missing_events() {
        let one = Json::parse(&hooks_json("claude", CMD)).unwrap();
        let stop = one.get("hooks").unwrap().get("Stop").unwrap().to_string();
        let old = format!("{{\"hooks\":{{\"Stop\":{stop}}}}}");
        let path = file_with("partial", &old);
        let out = install("claude", &path, CMD).unwrap();
        let want: Vec<&str> =
            hook_events("claude").iter().copied().filter(|e| *e != "Stop").collect();
        assert_eq!(events_of(&out), want);
        let new = fs::read_to_string(&path).unwrap();
        assert_eq!(commands_in(&new, "Stop"), vec![CMD]);
        check_all_events("claude", &new, CMD);
    }

    #[test]
    fn handles_empty_and_compact_files() {
        for old in [
            "{}",
            "{ }",
            "{\"hooks\":{}}",
            "{\"a\":1}",
            "{\"hooks\":{\"Stop\":[]}}",
            "{\n}\n",
            "  \n",
            "",
        ] {
            let path = file_with("small", old);
            install("claude", &path, CMD).unwrap();
            let new = fs::read_to_string(&path).unwrap();
            check_all_events("claude", &new, CMD);
            assert_eq!(install("claude", &path, CMD).unwrap(), Outcome::Already {}, "{old:?}");
        }
    }

    #[test]
    fn refuses_files_it_does_not_know() {
        let bad = [
            "{",
            "not json",
            "[]",
            "{\"hooks\": 5}",
            "{\"hooks\": []}",
            "{\"hooks\": {\"Stop\": {}}}",
            "{\"hooks\": {\"Stop\": [1]}}",
            "{\"hooks\": {\"Stop\": [{\"hooks\": {}}]}}",
            "\u{feff}{}",
            "{\"a\":1,\"a\":2}",
            "{\"hooks\":{\"Stop\":[]},\"hooks\":{\"Notification\":[]}}",
            "{\"hooks\":{\"Stop\":[],\"Stop\":[]}}",
        ];
        for old in bad {
            let path = file_with("refuse", old);
            let err = install("claude", &path, CMD).unwrap_err();
            assert!(!err.is_empty());
            assert_eq!(fs::read_to_string(&path).unwrap(), old, "{old:?}");
            assert!(!sibling(&path, ".lazier-bak").exists());
            assert!(!tmp_path(&path).exists());
        }
    }

    fn count_hooks(text: &str, agent: &str) -> usize {
        text.matches(&format!(" hook {agent}\"")).count()
    }

    #[test]
    fn a_renamed_binary_installs_once() {
        let command = "'/opt/bin/lz' hook claude";
        let path = file_with("renamed", "{}");
        install("claude", &path, command).unwrap();
        assert_eq!(install("claude", &path, command).unwrap(), Outcome::Already {});
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(count_hooks(&text, "claude"), hook_events("claude").len());
        for event in hook_events("claude") {
            assert_eq!(commands_in(&text, event), vec![command.to_string()], "{event}");
        }
    }

    #[test]
    fn a_moved_binary_is_replaced_in_place() {
        let old = "{\n  \"keep\": 1.50,\n  \"hooks\": {\n    \"Stop\": [\n      { \"hooks\": [{ \"type\": \"command\", \"command\": \"other\" }] },\n      { \"hooks\": [{ \"type\": \"command\", \"command\": \"'/old dir/lazier' hook claude\", \"timeout\": 5 }] }\n    ],\n    \"SessionEnd\": [\n      { \"hooks\": [{ \"type\": \"command\", \"command\": \"/older/lazier hook claude\" }] }\n    ]\n  }\n}\n";
        let path = file_with("moved", old);
        let out = install("claude", &path, CMD).unwrap();
        let Outcome::Added { events, updated } = out else { panic!() };
        assert!(!events.contains(&"Stop") && !events.contains(&"SessionEnd"));
        assert_eq!(
            updated,
            vec![
                "Stop: updated /old dir/lazier -> /opt/bin/lazier".to_string(),
                "SessionEnd: updated /older/lazier -> /opt/bin/lazier".to_string(),
            ]
        );
        let new = fs::read_to_string(&path).unwrap();
        assert_eq!(commands_in(&new, "Stop"), vec!["other", CMD]);
        assert_eq!(commands_in(&new, "SessionEnd"), vec![CMD]);
        assert!(new.contains("\"timeout\": 5"));
        assert!(new.starts_with("{\n  \"keep\": 1.50,\n  \"hooks\": {\n    \"Stop\": ["));
        assert_eq!(count_hooks(&new, "claude"), hook_events("claude").len());
        assert_eq!(fs::read_to_string(sibling(&path, ".lazier-bak")).unwrap(), old);
        assert_eq!(install("claude", &path, CMD).unwrap(), Outcome::Already {});
        assert_eq!(fs::read_to_string(&path).unwrap(), new);
    }

    #[test]
    fn a_foreign_command_is_kept() {
        let old = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"/usr/bin/other hook claude"},{"type":"command","command":"/x/notlazier hook claude"},{"type":"command","command":"lazier-wrapper hook claude"}]}]}}"#;
        let path = file_with("foreign", old);
        install("claude", &path, CMD).unwrap();
        let new = fs::read_to_string(&path).unwrap();
        let stop = commands_in(&new, "Stop");
        assert_eq!(stop.len(), 4);
        assert_eq!(
            &stop[..3],
            [
                "/usr/bin/other hook claude",
                "/x/notlazier hook claude",
                "lazier-wrapper hook claude"
            ]
        );
        assert_eq!(stop[3], CMD);
    }

    #[test]
    fn a_moved_hook_is_found_by_the_check_and_healed_for_every_agent() {
        for agent in AGENTS {
            let old_cmd = format!("/old/lazier hook {agent}");
            let new_cmd = format!("/new/lz hook {agent}");
            let path = file_with(agent, "{}");
            install(agent, &path, &old_cmd).unwrap();
            assert!(missing_events(agent, &path, &old_cmd).unwrap().is_empty());
            assert_eq!(missing_events(agent, &path, &new_cmd).unwrap(), hook_events(agent));
            let Outcome::Added { events, updated } = install(agent, &path, &new_cmd).unwrap()
            else {
                panic!()
            };
            assert!(events.is_empty());
            assert_eq!(updated.len(), hook_events(agent).len());
            assert!(missing_events(agent, &path, &new_cmd).unwrap().is_empty());
            let text = fs::read_to_string(&path).unwrap();
            check_all_events(agent, &text, &new_cmd);
            assert!(!text.contains("/old/lazier"));
            assert_eq!(install(agent, &path, &new_cmd).unwrap(), Outcome::Already {});
        }
    }

    #[test]
    fn checking_changes_nothing() {
        let dir = temp_dir("check");
        let path = dir.join("settings.json");
        assert_eq!(missing_events("claude", &path, CMD).unwrap(), hook_events("claude"));
        assert!(!path.exists());
        install("claude", &path, CMD).unwrap();
        assert!(missing_events("claude", &path, CMD).unwrap().is_empty());
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, "{\"x\":1}").unwrap();
        assert_eq!(missing_events("claude", &path, CMD).unwrap(), hook_events("claude"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"x\":1}");
        assert!(bytes.len() > 10);
        fs::write(&path, "oops").unwrap();
        assert!(missing_events("claude", &path, CMD).is_err());
    }

    #[test]
    fn installs_codex_and_gemini_with_their_own_events() {
        for agent in ["codex", "gemini"] {
            let path = file_with(agent, "{\"model\":\"x\"}");
            let cmd = format!("/opt/bin/lazier hook {agent}");
            let out = install(agent, &path, &cmd).unwrap();
            assert_eq!(events_of(&out), hook_events(agent));
            let new = fs::read_to_string(&path).unwrap();
            check_all_events(agent, &new, &cmd);
            assert!(!new.contains("PreToolUse"));
        }
        assert!(hooks_json("gemini", CMD).contains("\"BeforeAgent\""));
        assert!(!hooks_json("codex", CMD).contains("\"Notification\""));
    }

    #[test]
    fn finds_each_settings_file_from_the_environment() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        let home = env(&[("HOME", "/h")]);
        let path = |agent: &str, get: &dyn Fn(&str) -> Option<String>| settings_path(agent, get);
        assert_eq!(path("claude", &home), Some(PathBuf::from("/h/.claude/settings.json")));
        assert_eq!(path("codex", &home), Some(PathBuf::from("/h/.codex/hooks.json")));
        assert_eq!(path("gemini", &home), Some(PathBuf::from("/h/.gemini/settings.json")));
        let custom = env(&[("HOME", "/h"), ("CLAUDE_CONFIG_DIR", "/c"), ("CODEX_HOME", "/x")]);
        assert_eq!(path("claude", &custom), Some(PathBuf::from("/c/settings.json")));
        assert_eq!(path("codex", &custom), Some(PathBuf::from("/x/hooks.json")));
        let empty = env(&[("CLAUDE_CONFIG_DIR", "")]);
        assert_eq!(path("claude", &empty), None);
        let win = env(&[("USERPROFILE", "/u")]);
        assert_eq!(path("claude", &win), Some(PathBuf::from("/u/.claude/settings.json")));
        assert_eq!(path("nobody", &home), None);
    }

    #[test]
    fn builds_the_hook_command() {
        if cfg!(unix) {
            assert_eq!(
                command_for(Path::new("/opt/bin/lazier"), "claude"),
                "'/opt/bin/lazier' hook claude"
            );
            assert_eq!(
                command_for(Path::new("/my apps/lazier"), "codex"),
                "'/my apps/lazier' hook codex"
            );
        }
        assert!(hook_command("gemini").ends_with(" hook gemini"));
    }

    #[test]
    fn quotes_a_path_for_the_shell() {
        assert_eq!(quote_path("/a b/it's", false), "'/a b/it'\\''s'");
        assert_eq!(quote_path("a\\b", false), "'a\\b'");
    }

    #[test]
    fn writes_a_windows_path_with_forward_slashes() {
        let text = quote_path("C:\\Users\\me\\.cargo\\bin\\lazier.exe", true);
        assert_eq!(text, "'C:/Users/me/.cargo/bin/lazier.exe'");
        let cmd = format!("{text} hook claude");
        assert!(is_ours(&cmd, "claude", &cmd));
        assert_eq!(quote_path("C:\\it's\\x", true), "'C:/it'\\''s/x'");
    }

    #[test]
    fn knows_its_own_command_in_every_form() {
        assert!(is_ours("/a/lazier hook claude", "claude", CMD));
        assert!(is_ours("\"/my apps/lazier\" hook claude", "claude", CMD));
        assert!(is_ours("'/my apps/lazier' hook claude", "claude", CMD));
        assert!(is_ours("'/it'\\''s/lazier' hook claude", "claude", CMD));
        assert!(is_ours("C:\\bin\\lazier.exe hook claude", "claude", CMD) || cfg!(unix));
        assert!(!is_ours("/a/lazier hook codex", "claude", CMD));
        assert!(!is_ours("/a/other hook claude", "claude", CMD));
        assert!(!is_ours("'/a/other' hook claude", "claude", CMD));
        assert!(is_ours("'/a/other' hook claude", "claude", "'/a/other' hook claude"));
        assert!(is_ours("/a/other hook claude", "claude", "\"/a/other\" hook claude"));
        assert!(!is_ours("lazier hook claude --x", "claude", CMD));
    }

    #[cfg(unix)]
    fn run_written_command(dir_name: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("quote").join(dir_name);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("lazier");
        fs::write(&exe, "#!/bin/sh\necho \"ran:$#:$1:$2\"\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let settings = dir.join("s.json");
        let command = command_for(&exe, "claude");
        install("claude", &settings, &command).unwrap();
        let text = fs::read_to_string(&settings).unwrap();
        assert_eq!(commands_in(&text, "Stop"), vec![command.clone()]);
        assert!(is_ours(&command, "claude", &command));
        let out = std::process::Command::new("sh").arg("-c").arg(&command).output().unwrap();
        assert!(out.status.success(), "{dir_name}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn the_written_command_runs_for_odd_folder_names() {
        let names = [
            "plain",
            "with space",
            "sq'uote",
            "dq\"uote",
            "dollar$HOME",
            "bt`id`",
            "semi;colon",
            "a&b",
            "back\\slash",
            "all ' \" $HOME `id` ; & \\ end",
            "caf\u{e9}",
        ];
        for name in names {
            assert_eq!(run_written_command(name), "ran:2:hook:claude", "{name}");
        }
    }

    #[test]
    fn the_printed_json_parses_and_lists_every_event() {
        let text = claude_hooks_json();
        let json = Json::parse(&text).unwrap();
        for name in hook_events("claude") {
            let entry = &json.get("hooks").unwrap().get(name).unwrap().as_array().unwrap()[0];
            let cmd = &entry.get("hooks").unwrap().as_array().unwrap()[0];
            assert_eq!(cmd.str_at("type"), Some("command"));
            assert!(cmd.str_at("command").unwrap().ends_with(" hook claude"));
        }
        assert!(!text.contains("PreToolUse"));
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_symlink_and_keeps_it() {
        let dir = temp_dir("link");
        let real = dir.join("real.json");
        let link = dir.join("settings.json");
        fs::write(&real, "{\"a\":1}").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        install("claude", &link, CMD).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        check_all_events("claude", &fs::read_to_string(&real).unwrap(), CMD);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let path = file_with("mode", "{}");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        install("claude", &path, CMD).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn names_the_repeated_key() {
        let path = file_with("dup", "{\"hooks\":{},\"x\":1,\"hooks\":{}}");
        let err = install("claude", &path, CMD).unwrap_err();
        assert!(err.contains("\"hooks\"") && err.contains("twice"), "{err}");
        let path = file_with("dup2", "{\"hooks\":{\"Stop\":[],\"Stop\":[]}}");
        assert!(install("claude", &path, CMD).unwrap_err().contains("inside"));
    }

    #[test]
    fn keeps_the_first_backup() {
        let old = "{\"a\":1}";
        let path = file_with("firstbak", old);
        install("claude", &path, CMD).unwrap();
        let mid = fs::read_to_string(&path).unwrap();
        assert_ne!(mid, old);
        fs::write(&path, mid.replace("\"a\":1", "\"a\":2")).unwrap();
        install("codex", &path, "/opt/bin/lazier hook codex").unwrap();
        assert_eq!(fs::read_to_string(sibling(&path, ".lazier-bak")).unwrap(), old);
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_read_only_file() {
        let path = file_with("readonly", "{\"a\":1}");
        set_mode(&path, 0o444);
        let err = install("claude", &path, CMD).unwrap_err();
        assert!(err.contains("read-only"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":1}");
        assert!(!sibling(&path, ".lazier-bak").exists());
        assert!(!tmp_path(&path).exists());
        assert_eq!(install("claude", &path, CMD).unwrap_err(), err);
    }

    #[cfg(unix)]
    #[test]
    fn a_stale_read_only_backup_does_not_block() {
        let path = file_with("stalebak", "{\"a\":1}");
        let bak = sibling(&path, ".lazier-bak");
        fs::write(&bak, "old backup").unwrap();
        set_mode(&bak, 0o444);
        install("claude", &path, CMD).unwrap();
        check_all_events("claude", &fs::read_to_string(&path).unwrap(), CMD);
        assert_eq!(fs::read_to_string(&bak).unwrap(), "old backup");
    }

    #[cfg(unix)]
    #[test]
    fn the_temp_file_has_the_old_mode_from_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("tmpmode");
        let tmp = dir.join("t");
        let file = create_tmp(&tmp, Some(0o600)).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(create_tmp(&tmp, Some(0o600)).is_ok());
        let path = dir.join("s.json");
        fs::write(&path, "{}").unwrap();
        set_mode(&path, 0o600);
        install("claude", &path, CMD).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(sibling(&path, ".lazier-bak")).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
