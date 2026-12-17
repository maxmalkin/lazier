use super::model::{Model, Out, Overlay, Row, Screen, Then};
use crate::git::slop::{Request, RowId, valid_name};

impl Model {
    pub fn confirm_land(&mut self, id: RowId) {
        let Some(r) = self.row(id) else { return };
        let text = format!(
            "Land {} onto {}?\nIt is rebased first, then {} moves forward.",
            r.name(),
            self.base.name,
            self.base.name
        );
        self.overlay = Overlay::Confirm { text, then: Then::Land(id) };
    }

    pub fn confirm_remove(&mut self, id: RowId) {
        let Some(r) = self.row(id) else { return };
        if r.meta.main {
            return self.say(false, "the main worktree cannot be removed");
        }
        let text =
            format!("Remove the worktree {}?\nIts branch goes too, if it is merged.", r.name());
        self.overlay = Overlay::Confirm { text, then: Then::Remove(id, false) };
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
    }

    pub fn full_lazier(&mut self, id: RowId) {
        if let Some(path) = self.path_of(id).map(|p| p.to_path_buf()) {
            self.out.push(Out::Full(path));
        }
    }

    pub fn row_ids(&self) -> Vec<RowId> {
        self.sorted().map(Row::id).collect()
    }
}
