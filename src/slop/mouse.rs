use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::layout::{self, Pane};
use super::model::{Model, Overlay, Screen};
use super::view;

const WHEEL_LINES: isize = 3;

fn inside(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.right() && y >= r.y && y < r.bottom()
}

impl Model {
    pub fn on_mouse(&mut self, ev: MouseEvent) -> bool {
        let dir = match ev.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::Down(MouseButton::Left) => 0,
            _ => return false,
        };
        if let Overlay::Help(at) = self.overlay {
            self.overlay = Overlay::Help(at.saturating_add_signed(dir * WHEEL_LINES));
            return true;
        }
        if !matches!(self.overlay, Overlay::None) {
            return false;
        }
        let Some(p) = layout::panes(self).into_iter().find(|p| inside(p.rect, ev.column, ev.row))
        else {
            return false;
        };
        match dir {
            d if self.screen == Screen::Grid => self.grid_mouse(p, d),
            0 => self.click(p, ev.row),
            d => self.wheel(p, d),
        }
        true
    }

    fn grid_mouse(&mut self, p: Pane, d: isize) {
        let at = usize::from(p.id.saturating_sub(1));
        if d == 0 {
            return self.click_tile(at);
        }
        if let Some(id) = self.grid_page().ids.get(at).copied() {
            self.grid_scroll(id, d * WHEEL_LINES);
        }
    }

    fn click(&mut self, p: Pane, y: u16) {
        self.focus_pane(p.id);
        if matches!((self.screen, p.id), (Screen::Agents, 5)) {
            return self.click_hook(p, y);
        }
        let Some(idx) = view::list_hit(self, p.id, p.rect, y) else { return };
        match (self.screen, p.id) {
            (Screen::Board, 1) => self.click_row(idx),
            (Screen::Board, 3) | (Screen::Focus(_), 4) => self.pick_file_at(idx),
            (Screen::Land, 1) => self.set_land_cur(idx),
            (Screen::Agents, 1) => self.agents_cur = idx,
            _ => {}
        }
    }

    fn click_hook(&mut self, p: Pane, y: u16) {
        let Some(line) = usize::from(y).checked_sub(usize::from(p.rect.y) + 1) else { return };
        let line = line + self.scroll[5];
        let starts = view::hook_starts(self);
        if let Some(i) = starts.iter().rposition(|s| *s <= line) {
            self.hooks_cur = i;
        }
    }

    fn click_row(&mut self, idx: usize) {
        let Some(id) = self.row_ids().get(idx).copied() else { return };
        if self.pinned && id == self.selected {
            return self.open_selected();
        }
        self.select_row(id);
    }

    fn pick_file_at(&mut self, idx: usize) {
        let id = self.current().unwrap_or(self.selected);
        let path = self.row(id).and_then(|r| r.summary.as_ref()).and_then(|s| s.files.get(idx));
        if let Some(f) = path {
            self.file = Some(f.path.clone());
            self.scroll[0] = 0;
        }
    }

    fn wheel(&mut self, p: Pane, d: isize) {
        if view::list_shape(self, p.id).is_none() {
            return self.scroll_by(p.id, d * WHEEL_LINES);
        }
        match (self.screen, p.id) {
            (Screen::Board, 1) => self.move_sel(d),
            (Screen::Board, 3) | (Screen::Focus(_), 4) => self.pick_file(d),
            (Screen::Land, 1) => {
                let len = self.queue().len();
                self.land_step_list(d, len);
            }
            (Screen::Agents, 1) => self.agents_move(1, d),
            _ => {}
        }
    }
}
