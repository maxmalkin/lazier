use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::layout;
use super::model::{BriefUse, Model, Overlay, Screen, Then};
use super::view;
use crate::git::slop::Request;

fn step(code: KeyCode) -> Option<isize> {
    match code {
        KeyCode::Char('j') | KeyCode::Down => Some(1),
        KeyCode::Char('k') | KeyCode::Up => Some(-1),
        _ => None,
    }
}

impl Model {
    pub fn on_key(&mut self, key: KeyEvent) {
        if self.overlay_key(key) {
            return;
        }
        self.message = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('c') {
                self.quit = true;
            }
            return;
        }
        if key.code == KeyCode::Char('?') {
            self.overlay = Overlay::Help(0);
            return;
        }
        match self.screen {
            Screen::Board => self.board_key(key.code),
            Screen::Focus(id) => self.focus_key(id, key.code),
            Screen::Grid => self.grid_key(key.code),
            Screen::Land => self.land_key(key.code),
            Screen::Agents => self.agents_key(key.code),
        }
    }

    fn overlay_key(&mut self, key: KeyEvent) -> bool {
        match self.overlay.clone() {
            Overlay::None => return false,
            Overlay::Help(at) => self.help_key(key.code, at),
            Overlay::Confirm { then, armed, .. } => self.confirm_key(key, then, armed),
            Overlay::Input { prompt, buf } => self.input_key(key, prompt, buf),
            Overlay::Error { .. } => self.overlay = Overlay::None,
        }
        true
    }

    fn help_key(&mut self, code: KeyCode, at: usize) {
        self.overlay = match step(code) {
            Some(d) => Overlay::Help(at.saturating_add_signed(d)),
            None => Overlay::None,
        };
    }

    fn confirm_key(&mut self, key: KeyEvent, then: Then, armed: bool) {
        let plain = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let yes = if matches!(then, Then::Remove(_, true)) { 'f' } else { 'y' };
        match key.code {
            KeyCode::Char(c) if c == yes && armed && plain => {
                self.overlay = Overlay::None;
                self.run_then(then);
            }
            KeyCode::Char('n') | KeyCode::Esc if plain => self.overlay = Overlay::None,
            _ => {}
        }
    }

    fn input_key(&mut self, key: KeyEvent, prompt: String, mut buf: String) {
        match key.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => {
                self.overlay = Overlay::None;
                self.submit_new(buf);
            }
            KeyCode::Backspace => {
                buf.pop();
                self.overlay = Overlay::Input { prompt, buf };
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                buf.push(c);
                self.overlay = Overlay::Input { prompt, buf };
            }
            _ => {}
        }
    }

    fn board_key(&mut self, code: KeyCode) {
        if let Some(d) = step(code) {
            return self.board_step(d);
        }
        let id = self.selected;
        match code {
            KeyCode::Enter => self.open_selected(),
            KeyCode::Char('L') => self.go_land(),
            KeyCode::Char('a') => self.go_agents(),
            KeyCode::Char('g') => self.go_grid(),
            KeyCode::Char(' ') => self.toggle_mark(id),
            KeyCode::Esc => self.grid.marked.clear(),
            KeyCode::Char('J') => self.pick_file(1),
            KeyCode::Char('K') => self.pick_file(-1),
            KeyCode::Char('t') => self.do_terminal(id),
            KeyCode::Char('l') => self.confirm_land(id),
            KeyCode::Char('r') => self.do_rebase(id),
            KeyCode::Char('R') => self.do_rebase_all(),
            KeyCode::Char('n') => self.ask_new(),
            KeyCode::Char('d') => self.confirm_remove(id),
            KeyCode::Char('q') => self.quit = true,
            KeyCode::PageDown => self.scroll_page(1),
            KeyCode::PageUp => self.scroll_page(-1),
            KeyCode::Char(c @ ('0'..='4')) => self.set_focus(c as u8 - b'0'),
            _ => {}
        }
    }

    fn focus_key(&mut self, id: u32, code: KeyCode) {
        if let Some(d) = step(code) {
            return self.focus_step(id, d);
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') if self.grid.back => self.show_grid(),
            KeyCode::Esc | KeyCode::Char('q') => self.go_board(),
            KeyCode::Enter => self.full_lazier(id),
            KeyCode::Char('t') => self.do_terminal(id),
            KeyCode::Char('l') => self.confirm_land(id),
            KeyCode::Char('r') => self.do_rebase(id),
            KeyCode::Char('b') => self.want_brief(id, BriefUse::Copy),
            KeyCode::PageDown => self.scroll_page(1),
            KeyCode::PageUp => self.scroll_page(-1),
            KeyCode::Char(c @ ('0'..='4')) => self.focus_panel(c as u8 - b'0'),
            _ => {}
        }
    }

    pub fn land_key(&mut self, code: KeyCode) {
        let len = self.queue().len();
        self.land_cur = self.land_cur.min(len.saturating_sub(1));
        if let Some(d) = step(code) {
            return self.land_step(d, len);
        }
        let id = self.current();
        match (code, id) {
            (KeyCode::Esc | KeyCode::Char('q'), _) => self.go_board(),
            (KeyCode::Char('J'), _) => self.move_queued(1),
            (KeyCode::Char('K'), _) => self.move_queued(-1),
            (KeyCode::Char('R'), _) => self.do_rebase_all(),
            (KeyCode::Char('l'), Some(id)) => self.confirm_land(id),
            (KeyCode::Char('r'), Some(id)) => self.do_rebase(id),
            (KeyCode::Char('y'), Some(id)) => self.want_brief(id, BriefUse::Copy),
            (KeyCode::Char('s'), Some(id)) => self.send_brief(id),
            (KeyCode::PageDown, _) => self.scroll_page(1),
            (KeyCode::PageUp, _) => self.scroll_page(-1),
            (KeyCode::Char(c @ ('1'..='4')), _) => self.land_panel(c as u8 - b'0'),
            _ => {}
        }
    }

    fn land_step(&mut self, d: isize, len: usize) {
        if matches!(self.focus, 2..=4) {
            return self.scroll_by(self.focus, d);
        }
        self.land_step_list(d, len);
    }

    pub fn land_step_list(&mut self, d: isize, len: usize) {
        let at = self.land_cur.saturating_add_signed(d).min(len.saturating_sub(1));
        self.set_land_cur(at);
    }

    pub fn set_land_cur(&mut self, at: usize) {
        if at != self.land_cur {
            self.land_cur = at;
            self.scroll = [0; 8];
        }
    }

    fn move_queued(&mut self, d: isize) {
        let mut q = self.queue();
        let from = self.land_cur;
        let Some(to) = from.checked_add_signed(d).filter(|t| *t < q.len() && from < q.len()) else {
            return;
        };
        q.swap(from, to);
        self.land_queue = q;
        self.land_cur = to;
    }

    fn send_brief(&mut self, id: u32) {
        if !self.env.in_tmux {
            return self
                .say(false, "lazier is not in tmux: start it inside tmux to send the brief");
        }
        if self.pane_of(id).is_none() {
            return self.say(false, "no tmux pane is known for this row: copy the brief with y");
        }
        self.want_brief(id, BriefUse::Send);
    }

    fn land_panel(&mut self, panel: u8) {
        if panel > 4 {
            return;
        }
        let old = self.lower;
        if panel >= 2 {
            self.lower = panel;
        }
        if layout::find(self, panel).is_some() {
            self.focus = panel;
        } else {
            self.lower = old;
        }
    }

    pub fn focus_pane(&mut self, id: u8) {
        match self.screen {
            Screen::Board => self.set_focus(id),
            Screen::Focus(_) => self.focus_panel(id),
            Screen::Grid => self.pick_tile(usize::from(id.saturating_sub(1))),
            Screen::Land => self.land_panel(id),
            Screen::Agents => self.agents_panel(id),
        }
    }

    pub fn agents_key(&mut self, code: KeyCode) {
        if let Some(d) = step(code) {
            return self.agents_step(d);
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.go_board(),
            KeyCode::Tab => self.focus = if self.focus == 5 { 1 } else { 5 },
            KeyCode::Char('i') => self.install_hook(),
            KeyCode::Char('y') => self.copy_claude_json(),
            KeyCode::Char(c @ ('1'..='6')) => self.agents_panel(c as u8 - b'0'),
            _ => {}
        }
    }

    fn agents_step(&mut self, d: isize) {
        match self.focus {
            1 | 5 => self.agents_move(self.focus, d),
            p => self.scroll_by(p, d),
        }
    }

    pub fn agents_move(&mut self, list: u8, d: isize) {
        if list == 1 {
            let last = self.rows.len().saturating_sub(1);
            self.agents_cur = self.agents_cur.saturating_add_signed(d).min(last);
        } else {
            let last = self.hooks.len().saturating_sub(1);
            self.hooks_cur = self.hooks_cur.saturating_add_signed(d).min(last);
            self.scroll_to_hook();
        }
    }

    pub fn scroll_to_hook(&mut self) {
        let starts = view::hook_starts(self);
        let at = starts.get(self.hooks_cur).copied().unwrap_or(0);
        let max = layout::find(self, 5).map_or(0, |r| view::max_scroll(self.panel_len(5), r));
        self.scroll[5] = at.min(max);
    }

    fn agents_panel(&mut self, panel: u8) {
        let old = self.lower;
        if panel >= 2 {
            self.lower = panel;
        }
        if layout::find(self, panel).is_some() {
            self.focus = panel;
        } else {
            self.lower = old;
        }
    }

    fn copy_claude_json(&mut self) {
        self.push(Request::Copy(crate::install::claude_hooks_json()));
        self.say(true, "the Claude hooks JSON is copied");
    }

    fn focus_panel(&mut self, panel: u8) {
        let old = self.lower;
        if panel <= 3 {
            self.lower = panel;
        }
        if layout::find(self, panel).is_some() {
            self.focus = panel;
        } else {
            self.lower = old;
        }
    }

    fn focus_step(&mut self, id: u32, d: isize) {
        match self.focus {
            0 | 2 => self.scroll_by(self.focus, d),
            _ => {
                self.pick_file(d);
                let _ = id;
            }
        }
    }

    pub fn open_selected(&mut self) {
        if self.row(self.selected).is_some() {
            self.go_focus(self.selected);
        }
    }

    pub fn set_focus(&mut self, panel: u8) {
        if layout::find(self, panel).is_some() {
            self.focus = panel;
        }
    }

    fn board_step(&mut self, d: isize) {
        match self.focus {
            3 => self.pick_file(d),
            0 | 2 | 4 => self.scroll_by(self.focus, d),
            _ => self.move_sel(d),
        }
    }

    pub fn move_sel(&mut self, d: isize) {
        let ids = self.row_ids();
        if ids.is_empty() {
            return;
        }
        let at = self.cursor().saturating_add_signed(d).min(ids.len() - 1);
        self.select_row(ids[at]);
    }

    pub fn select_row(&mut self, id: u32) {
        self.pinned = true;
        if self.selected != id {
            self.selected = id;
            self.file = None;
            self.scroll = [0; 8];
        }
    }

    pub fn pick_file(&mut self, d: isize) {
        let id = self.current().unwrap_or(self.selected);
        let Some(files) = self.row(id).and_then(|r| r.summary.as_ref()).map(|s| &s.files) else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let at = self.file_index(id).saturating_add_signed(d).min(files.len() - 1);
        self.file = Some(files[at].path.clone());
        self.scroll[0] = 0;
    }

    pub fn scroll_by(&mut self, panel: u8, d: isize) {
        let Some(rect) = layout::find(self, panel) else { return };
        let max = view::max_scroll(self.panel_len(panel), rect);
        let at = self.scroll[panel as usize].saturating_add_signed(d).min(max);
        self.scroll[panel as usize] = at;
    }

    pub fn scroll_page(&mut self, dir: isize) {
        let panel =
            if self.focus == 0 || !matches!(self.screen, Screen::Board) { 0 } else { self.focus };
        let h = layout::find(self, panel).map_or(1, |r| r.height.saturating_sub(2) as isize);
        self.scroll_by(panel, dir * h.max(1));
    }

    pub fn panel_len(&self, panel: u8) -> usize {
        view::panel_len(self, panel)
    }
}
