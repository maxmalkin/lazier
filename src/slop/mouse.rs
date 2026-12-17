use ratatui::crossterm::event::{KeyCode, MouseEvent};

use super::model::Model;

impl Model {
    pub fn on_mouse(&mut self, _m: MouseEvent) {}

    pub fn land_key(&mut self, code: KeyCode) {
        if matches!(code, KeyCode::Esc) {
            self.go_board();
        }
    }

    pub fn agents_key(&mut self, code: KeyCode) {
        if matches!(code, KeyCode::Esc) {
            self.go_board();
        }
    }
}
