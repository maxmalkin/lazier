use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;

use crate::ui;

pub const MAX_LINES: usize = 4000;

fn plain(text: &str) -> String {
    text.replace('\t', "    ").replace('\r', "")
}

pub fn parse_diff(text: &str) -> Vec<Line<'static>> {
    text.lines().take(MAX_LINES).map(|l| ui::diff_line(&plain(l))).collect()
}

pub fn conflict_lines(text: &str) -> Vec<Line<'static>> {
    let mut side = 0u8;
    let mut out = Vec::new();
    for raw in text.lines().take(MAX_LINES) {
        let l = plain(raw);
        let mark = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        if l.starts_with("<<<<<<<") {
            side = 1;
            out.push(Line::styled(l, mark));
        } else if l.starts_with("=======") && side == 1 {
            side = 2;
            out.push(Line::styled(l, mark));
        } else if l.starts_with(">>>>>>>") && side == 2 {
            side = 0;
            out.push(Line::styled(l, mark));
        } else {
            let color = match side {
                1 => Color::Green,
                2 => Color::Yellow,
                _ => Color::Reset,
            };
            out.push(Line::styled(l, Style::new().fg(color)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(l: &Line) -> Option<Color> {
        l.style.fg
    }

    #[test]
    fn conflict_sides_get_their_colors() {
        let text = "a\n<<<<<<< main\nours\n=======\ntheirs\n>>>>>>> topic\nz\n";
        let lines = conflict_lines(text);
        let colors: Vec<_> = lines.iter().map(color).collect();
        let want = [
            Some(Color::Reset),
            Some(Color::Red),
            Some(Color::Green),
            Some(Color::Red),
            Some(Color::Yellow),
            Some(Color::Red),
            Some(Color::Reset),
        ];
        assert_eq!(colors, want);
    }

    #[test]
    fn a_diff_is_cut_and_has_no_tabs() {
        let big = "+x\n".repeat(MAX_LINES + 10);
        assert_eq!(parse_diff(&big).len(), MAX_LINES);
        let lines = parse_diff("+\tx\r\n-y");
        assert_eq!(lines[0].to_string(), "+    x");
        assert_eq!(color(&lines[0]), Some(Color::Green));
        assert_eq!(color(&lines[1]), Some(Color::Red));
    }
}
