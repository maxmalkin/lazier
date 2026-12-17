use ratatui::Frame;

use crate::slop::model::Model;
use crate::slop::time::Marks;

pub fn render(_frame: &mut Frame, _m: &Model, _marks: &Marks) {}

pub fn hints(_tmux: bool) -> Vec<(&'static str, &'static str)> {
    vec![("<esc>", "Back")]
}

pub fn land_rows(_m: &Model) -> usize {
    0
}
