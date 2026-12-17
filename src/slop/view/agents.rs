use ratatui::Frame;

use crate::slop::model::Model;
use crate::slop::time::Marks;

pub fn render(_frame: &mut Frame, _m: &Model, _marks: &Marks) {}

pub fn hints() -> Vec<(&'static str, &'static str)> {
    vec![("<esc>", "Back")]
}
