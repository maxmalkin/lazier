use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap};

use crate::git::slop::Summary;
use crate::slop::agent_log::Kind;
use crate::slop::model::Row;
use crate::slop::time::{Marks, age_of};
use crate::ui;

pub const SOFT: Color = Color::Rgb(146, 154, 170);
pub const AGENT: Color = Color::LightBlue;
pub const IDLE: Color = Color::Rgb(160, 172, 198);
pub const EXITED: Color = Color::Rgb(122, 130, 146);

pub fn border(focused: bool) -> Color {
    if focused { Color::Green } else { Color::DarkGray }
}

pub fn selected_bg(focused: bool) -> Color {
    if focused { Color::Rgb(38, 52, 84) } else { Color::Rgb(44, 47, 56) }
}

pub fn select(buf: &mut Buffer, area: Rect, focused: bool) {
    let area = area.intersection(buf.area);
    for at in area.positions() {
        if buf[at].bg == Color::Reset {
            buf[at].bg = selected_bg(focused);
        }
    }
}

pub fn block(title: &str, focused: bool) -> Block<'static> {
    let color = border(focused);
    let name = if focused { color } else { Color::Gray };
    Block::bordered()
        .title(Span::styled(title.to_string(), Style::new().fg(name).add_modifier(Modifier::BOLD)))
        .border_style(Style::new().fg(color))
}

pub fn count_title(block: Block<'static>, focused: bool, sel: usize, len: usize) -> Block<'static> {
    if len == 0 {
        return block;
    }
    let text = format!("{} of {}", sel + 1, len);
    block.title_bottom(Line::styled(text, Style::new().fg(border(focused))).right_aligned())
}

pub struct Geom {
    pub inner: Rect,
    pub first_y: u16,
    pub rowh: u16,
    pub visible: usize,
    pub offset: usize,
}

pub fn geom(area: Rect, head: bool, sel: usize, len: usize, rowh: u16) -> Geom {
    let inner = Block::bordered().inner(area);
    let skip = u16::from(head).min(inner.height);
    let rowh = rowh.max(1);
    let visible = ((inner.height - skip) / rowh) as usize;
    let offset = ui::list_offset(sel, len, visible);
    Geom { inner, first_y: inner.y + skip, rowh, visible, offset }
}

pub fn hit(area: Rect, head: bool, sel: usize, len: usize, rowh: u16, y: u16) -> Option<usize> {
    let g = geom(area, head, sel, len, rowh);
    let rel = y.checked_sub(g.first_y)? / g.rowh;
    let idx = g.offset + rel as usize;
    ((rel as usize) < g.visible && idx < len).then_some(idx)
}

pub struct Table<'a> {
    pub title: &'a str,
    pub focused: bool,
    pub sel: usize,
    pub len: usize,
    pub rowh: u16,
    pub head: Option<Line<'static>>,
}

pub fn rows_panel(
    frame: &mut Frame,
    area: Rect,
    t: &Table,
    row: &dyn Fn(usize, usize) -> Vec<Line<'static>>,
) {
    let block = count_title(block(t.title, t.focused), t.focused, t.sel, t.len);
    frame.render_widget(block, area);
    let g = geom(area, t.head.is_some(), t.sel, t.len, t.rowh);
    if let Some(head) = &t.head {
        let rect = Rect { height: 1, ..g.inner };
        frame.render_widget(Paragraph::new(head.clone()), rect);
    }
    let width = g.inner.width as usize;
    for (i, idx) in (g.offset..t.len.min(g.offset + g.visible)).enumerate() {
        let rect = Rect { y: g.first_y + i as u16 * g.rowh, height: g.rowh, ..g.inner };
        frame.render_widget(Paragraph::new(row(idx, width)), rect);
        if idx == t.sel {
            select(frame.buffer_mut(), rect, t.focused);
        }
    }
    if t.len > g.visible && g.visible > 0 {
        let mut state = ScrollbarState::new(t.len).position(t.sel);
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol("┃")
            .thumb_style(Style::new().fg(border(t.focused)));
        frame.render_stateful_widget(bar, area, &mut state);
    }
}

pub fn max_scroll(len: usize, area: Rect) -> usize {
    let h = Block::bordered().inner(area).height as usize;
    len.saturating_sub(h)
}

pub fn text_panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    focused: bool,
    lines: &[Line<'static>],
    scroll: usize,
) {
    text_slices(frame, area, title, focused, &[lines], scroll);
}

pub fn text_slices(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    focused: bool,
    parts: &[&[Line<'static>]],
    scroll: usize,
) {
    let b = block(title, focused);
    let inner = b.inner(area);
    frame.render_widget(b, area);
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let at = scroll.min(max_scroll(total, area));
    let shown: Vec<Line<'static>> =
        parts.iter().flat_map(|p| p.iter()).skip(at).take(inner.height as usize).cloned().collect();
    frame.render_widget(Paragraph::new(shown), inner);
}

pub fn window(len: usize, area: Rect, scroll: usize) -> (usize, usize) {
    let h = Block::bordered().inner(area).height as usize;
    (scroll.min(len.saturating_sub(h)), h)
}

pub fn wrapped_panel(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    focused: bool,
    lines: Vec<Line<'static>>,
    scroll: usize,
) {
    let b = block(title, focused);
    let inner = b.inner(area);
    frame.render_widget(b, area);
    let at = scroll.min(u16::MAX as usize) as u16;
    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).scroll((at, 0));
    frame.render_widget(p, inner);
}

pub fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

pub fn clip(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    let mut left = max;
    let mut out = Vec::new();
    for s in spans {
        let n = s.content.chars().count();
        if n <= left {
            left -= n;
            out.push(s);
            continue;
        }
        if left > 0 {
            out.push(Span::styled(ui::shorten(&s.content, left), s.style));
        }
        break;
    }
    out
}

pub fn lr(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let rw = width_of(&right);
    let cap = if rw + 9 <= width { width - rw - 1 } else { width / 2 };
    let mut spans = clip(left, cap);
    let used = width_of(&spans);
    let right = clip(right, width.saturating_sub(used + 1));
    spans.push(Span::raw(" ".repeat(width.saturating_sub(used + width_of(&right)))));
    spans.extend(right);
    Line::from(spans)
}

pub fn pad(text: &str, w: usize) -> String {
    let cut = ui::shorten(text, w);
    format!("{cut:<w$}")
}

pub fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), ui::DIM)
}

pub fn soft(text: impl Into<String>) -> Span<'static> {
    fg(text, SOFT)
}

pub fn fg(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

pub fn bold(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color).add_modifier(Modifier::BOLD))
}

pub fn badge(kind: Kind) -> (&'static str, Color) {
    match kind {
        Kind::Waiting => ("● WAITING", Color::Yellow),
        Kind::Error => ("✕ ERROR", Color::Red),
        Kind::Done => ("✓ DONE", Color::Green),
        Kind::Working => ("◐ WORKING", Color::Cyan),
        Kind::Idle => ("○ IDLE", IDLE),
        Kind::Exited => ("○ EXITED", EXITED),
    }
}

pub fn badge_span(kind: Kind) -> Span<'static> {
    let (text, color) = badge(kind);
    let (ink, fill) = match kind {
        Kind::Idle => (Color::White, Color::Rgb(74, 84, 106)),
        Kind::Exited => (SOFT, Color::Rgb(46, 50, 60)),
        _ => (Color::Black, color),
    };
    bold(format!(" {text:<9} "), ink).bg(fill)
}

pub fn msg_color(r: &Row, kind: Kind) -> Color {
    match kind {
        _ if r.log.last_t == 0 => Color::DarkGray,
        Kind::Waiting => Color::LightYellow,
        Kind::Error => Color::LightRed,
        _ => Color::Gray,
    }
}

pub fn count(n: u32, text: String, color: Color) -> Span<'static> {
    if n == 0 { dim(text) } else { fg(text, color) }
}

pub fn ahead_behind(s: &Summary) -> Vec<Span<'static>> {
    vec![
        count(s.ahead, format!("↑{}", s.ahead), Color::Cyan),
        Span::raw(" "),
        count(s.behind, format!("↓{}", s.behind), Color::Yellow),
    ]
}

pub fn need_span(n: usize) -> Span<'static> {
    if n == 0 {
        return dim("0 need you");
    }
    bold(format!(" {n} need you "), Color::Black).bg(Color::Yellow)
}

pub fn age(marks: &Marks, t: u64, now: u64) -> String {
    marks.age(t);
    age_of(t, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn lr_puts_the_right_side_at_the_edge() {
        let line = lr(vec![Span::raw("abc")], vec![Span::raw("12s")], 10);
        assert_eq!(text(&line), "abc    12s");
        let cut = lr(vec![Span::raw("abcdefghijkl")], vec![Span::raw("12s")], 10);
        assert_eq!(text(&cut), "abcd…  12s");
        assert_eq!(text(&cut).chars().count(), 10);
        let tiny = lr(vec![Span::raw("abc")], vec![Span::raw("12s")], 2);
        assert_eq!(text(&tiny).chars().count(), 2);
        let both =
            lr(vec![Span::raw("src/app.rs")], vec![Span::raw("+146 −40 ▲ also merge-tree")], 24);
        assert_eq!(text(&both).chars().count(), 24);
        assert!(text(&both).starts_with("src/app.rs"));
    }

    #[test]
    fn a_click_finds_its_row() {
        let area = Rect::new(0, 0, 20, 8);
        assert_eq!(hit(area, false, 0, 20, 1, 1), Some(0));
        assert_eq!(hit(area, false, 0, 20, 1, 3), Some(2));
        assert_eq!(hit(area, false, 10, 20, 1, 1), Some(5));
        assert_eq!(hit(area, false, 0, 20, 1, 0), None);
        assert_eq!(hit(area, false, 0, 20, 1, 7), None);
        assert_eq!(hit(area, false, 0, 2, 1, 5), None);
        assert_eq!(hit(area, false, 0, 6, 3, 4), Some(1));
        assert_eq!(hit(area, true, 0, 6, 1, 1), None);
        assert_eq!(hit(area, true, 0, 6, 1, 2), Some(0));
        assert_eq!(hit(Rect::new(0, 0, 1, 1), false, 0, 5, 1, 0), None);
    }

    #[test]
    fn clip_cuts_with_an_ellipsis() {
        let spans = vec![Span::raw("ab"), Span::raw("cdef")];
        assert_eq!(text(&Line::from(clip(spans.clone(), 4))), "abc…");
        assert_eq!(text(&Line::from(clip(spans, 9))), "abcdef");
    }
}
