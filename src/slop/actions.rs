use super::model::{HookState, HookStatus, Model, Out, Overlay, Row, Screen, Then};
use crate::git::slop::{Request, RowId, valid_name};
use crate::install::Outcome;

pub(super) fn installed_text(
    agent: &str,
    added: usize,
    updated: usize,
    path: &std::path::Path,
) -> String {
    let path = path.display();
    match (added, updated) {
        (n, 0) => format!("{agent}: added {n} hooks to {path}"),
        (0, n) => format!("{agent}: updated {n} hooks in {path}"),
        (a, u) => format!("{agent}: added {a} and updated {u} hooks in {path}"),
    }
}

impl Model {
    pub fn confirm_land(&mut self, id: RowId) {
        let Some(r) = self.row(id) else { return };
        if r.meta.main {
            return self.say(false, "this is the base branch: nothing to land");
        }
        let base = &self.base.name;
        let mut text = format!(
            "Land {} onto {base}?\nIt is rebased first, then {base} moves forward.",
            r.name()
        );
        text.push_str(&self.holder_note(id));
        self.overlay = Overlay::Confirm { text, then: Then::Land(id), armed: true };
    }

    fn holder_note(&self, skip: RowId) -> String {
        let base = &self.base.name;
        let holder =
            self.rows.iter().find(|r| r.id() != skip && r.branch().as_deref() == Some(base));
        let Some(h) = holder else {
            return format!("\nNo worktree has {base} checked out: only the branch moves.");
        };
        let path = super::view::cut_middle(&h.meta.path.to_string_lossy(), 60);
        format!("\nThe files of the worktree with {base} checked out change:\n{path}")
    }

    pub fn confirm_remove(&mut self, id: RowId) {
        let Some(r) = self.row(id) else { return };
        if r.meta.main {
            return self.say(false, "the main worktree cannot be removed");
        }
        let text =
            format!("Remove the worktree {}?\nIts branch goes too, if it is merged.", r.name());
        self.overlay = Overlay::Confirm { text, then: Then::Remove(id, false), armed: true };
    }

    pub fn run_then(&mut self, then: Then) {
        match then {
            Then::Land(id) => {
                let busy = self.busy(id);
                self.push(Request::Land { id, busy });
                self.say(true, "landing…");
            }
            Then::Remove(id, force) => {
                let busy = self.busy(id);
                self.push(Request::Remove { id, busy, force });
                self.say(true, "removing…");
            }
        }
    }

    pub fn do_rebase(&mut self, id: RowId) {
        let busy = self.busy(id);
        self.push(Request::Rebase { id, busy });
        self.say(true, "rebasing…");
    }

    pub fn do_rebase_all(&mut self) {
        let busy = self.busy_ids();
        self.push(Request::RebaseAll { busy });
        self.say(true, "rebasing every branch that is behind…");
    }

    pub fn do_terminal(&mut self, id: RowId) {
        if !self.env.in_tmux {
            return self.say(false, "lazier is not in tmux: start it inside tmux to use t");
        }
        match self.pane_of(id) {
            Some(pane) => self.push(Request::TmuxSelect { pane }),
            None => self.say(
                false,
                "no tmux pane is known for this row: run the agent in tmux with its hook installed",
            ),
        }
    }

    pub fn ask_new(&mut self) {
        self.overlay =
            Overlay::Input { prompt: "New worktree name".to_string(), buf: String::new() };
    }

    pub fn submit_new(&mut self, name: String) {
        match valid_name(&name) {
            Ok(()) => {
                self.push(Request::NewWorktree { name });
                self.say(true, "creating the worktree…");
            }
            Err(e) => self.say(false, e),
        }
    }

    pub fn go_board(&mut self) {
        self.screen = Screen::Board;
        self.focus = 1;
        self.scroll = [0; 8];
    }

    pub fn go_focus(&mut self, id: RowId) {
        self.grid.back = self.screen == Screen::Grid;
        self.screen = Screen::Focus(id);
        self.focus = 4;
        self.lower = 0;
        self.scroll = [0; 8];
    }

    pub fn go_land(&mut self) {
        self.screen = Screen::Land;
        self.focus = 1;
        self.lower = 4;
        self.scroll = [0; 8];
        let queue = self.queue();
        self.land_cur = queue.iter().position(|i| *i == self.selected).unwrap_or(0);
    }

    pub fn go_agents(&mut self) {
        self.screen = Screen::Agents;
        self.focus = 1;
        self.lower = 5;
        self.scroll = [0; 8];
        self.agents_cur = self.cursor();
        self.refresh_hooks();
    }

    pub fn refresh_hooks(&mut self) {
        let mut out = Vec::new();
        for agent in crate::agent::AGENTS {
            let path = (self.env.settings)(agent);
            let state = match &path {
                None => HookState::NoPath,
                Some(p) => {
                    match crate::install::missing_events(agent, p, &(self.env.command)(agent)) {
                        Ok(v) if v.is_empty() => HookState::Installed,
                        Ok(v) => HookState::Missing(v.len()),
                        Err(e) => HookState::Unknown(e),
                    }
                }
            };
            out.push(HookStatus { agent, path, state });
        }
        self.hooks = out;
        self.hooks_cur = self.hooks_cur.min(self.hooks.len().saturating_sub(1));
    }

    pub fn install_hook(&mut self) {
        let Some(h) = self.hooks.get(self.hooks_cur).cloned() else { return };
        let Some(path) = h.path else {
            return self.say(false, format!("no settings file is known for {}", h.agent));
        };
        let command = (self.env.command)(h.agent);
        match crate::install::install(h.agent, &path, &command) {
            Ok(Outcome::Added { events, updated }) => {
                let text = installed_text(h.agent, events.len(), updated.len(), &path);
                self.say(true, text)
            }
            Ok(Outcome::Already) => self.say(true, format!("{}: the hooks are in place", h.agent)),
            Err(e) => self.say(false, format!("{}: {e}", h.agent)),
        }
        self.refresh_hooks();
    }

    pub fn full_lazier(&mut self, id: RowId) {
        if self.action_runs() {
            return self.say(false, "an action runs; wait");
        }
        if let Some(path) = self.path_of(id).map(|p| p.to_path_buf()) {
            self.out.push(Out::Full(path));
        }
    }

    pub fn row_ids(&self) -> Vec<RowId> {
        self.sorted().map(Row::id).collect()
    }
}
