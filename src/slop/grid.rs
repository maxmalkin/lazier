use std::collections::HashMap;

use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;

use super::cache::Cache;
use super::layout;
use super::model::{DiffKey, DiffView, Model, Row, Screen};
use super::view;
use crate::git::slop::{Request, RowId};

const MAX_TILES: usize = 6;
const MIN_WIDTH: u16 = 40;
const MIN_HEIGHT: u16 = 9;

#[derive(Default)]
pub struct Tile {
    file: Option<String>,
    scrolled: (String, usize),
    diff: Cache<DiffKey, DiffView>,
}

#[derive(Default)]
pub struct Grid {
    pub marked: Vec<RowId>,
    pub ids: Vec<RowId>,
    pub back: bool,
    tiles: HashMap<RowId, Tile>,
}

impl Grid {
    pub fn remap(&mut self, map: impl Fn(RowId) -> Option<RowId>) {
        self.marked = self.marked.iter().filter_map(|id| map(*id)).collect();
        self.ids = self.ids.iter().filter_map(|id| map(*id)).collect();
        let tiles = std::mem::take(&mut self.tiles);
        self.tiles = tiles.into_iter().filter_map(|(id, t)| Some((map(id)?, t))).collect();
    }

    pub fn clear_diffs(&mut self) {
        self.tiles.values_mut().for_each(|t| t.diff.clear());
    }

    pub fn fill(&mut self, seq: u64, view: DiffView) {
        if let Some(t) = self.tiles.values_mut().find(|t| t.diff.asking(seq).is_some()) {
            t.diff.fill(seq, view);
        }
    }
}

fn limits(area: Rect) -> (usize, usize) {
    let fit = |len: u16, min: u16| usize::from(len / min).clamp(1, 3);
    (fit(area.width, MIN_WIDTH), fit(area.height, MIN_HEIGHT))
}

fn per_page(area: Rect) -> usize {
    let (cols, rows) = limits(area);
    (cols * rows).min(MAX_TILES)
}

fn columns(area: Rect, n: usize) -> usize {
    let (cols, rows) = limits(area);
    let score = |c: usize| {
        let width = usize::from(area.width) / c;
        let height = usize::from(area.height) / n.div_ceil(c);
        (width.min(height * 3), c)
    };
    (1..=cols.min(n)).filter(|c| n.div_ceil(*c) <= rows).max_by_key(|c| score(*c)).unwrap_or(1)
}

pub fn rects(area: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = columns(area, n);
    let lines = Layout::vertical(vec![Constraint::Fill(1); n.div_ceil(cols)]).split(area);
    let cells = |(i, line): (usize, &Rect)| {
        let count = cols.min(n - i * cols);
        Layout::horizontal(vec![Constraint::Fill(1); count]).split(*line).to_vec()
    };
    lines.iter().enumerate().flat_map(cells).collect()
}

pub struct Page {
    pub ids: Vec<RowId>,
    pub at: usize,
    pub count: usize,
}

impl Model {
    fn tiled(r: &Row) -> bool {
        !r.meta.prunable && r.shows_agent()
    }

    pub fn toggle_mark(&mut self, id: RowId) {
        if self.row(id).is_none() {
            return;
        }
        let marked = &mut self.grid.marked;
        match marked.iter().position(|m| *m == id) {
            Some(i) => {
                marked.remove(i);
            }
            None => marked.push(id),
        }
    }

    pub fn go_grid(&mut self) {
        let marks = &self.grid.marked;
        let ids: Vec<RowId> = self
            .sorted()
            .filter(|r| if marks.is_empty() { Self::tiled(r) } else { marks.contains(&r.id()) })
            .map(Row::id)
            .collect();
        if ids.is_empty() {
            return self.say(false, "no other worktree to show: press n to make one");
        }
        self.grid.ids = ids;
        self.show_grid();
    }

    pub fn show_grid(&mut self) {
        let Some(first) = self.grid.ids.first().copied() else { return self.go_board() };
        self.screen = Screen::Grid;
        self.focus = 1;
        self.scroll = [0; 8];
        let keep = Some(self.selected).filter(|id| self.grid.ids.contains(id));
        self.select_row(keep.unwrap_or(first));
    }

    pub fn grid_rows_changed(&mut self) {
        if self.grid.marked.is_empty() && !self.grid.ids.is_empty() {
            let new: Vec<RowId> = self
                .rows
                .iter()
                .filter(|r| Self::tiled(r) && !self.grid.ids.contains(&r.id()))
                .map(Row::id)
                .collect();
            self.grid.ids.extend(new);
        }
        if self.screen == Screen::Grid {
            self.show_grid();
        }
    }

    fn grid_at(&self) -> usize {
        self.grid.ids.iter().position(|id| *id == self.selected).unwrap_or(0)
    }

    pub fn grid_current(&self) -> Option<RowId> {
        self.grid.ids.get(self.grid_at()).copied()
    }

    pub fn grid_page(&self) -> Page {
        let size = per_page(layout::chrome(self).body);
        let at = self.grid_at() / size;
        let ids = self.grid.ids.iter().copied().skip(at * size).take(size).collect();
        Page { ids, at, count: self.grid.ids.len().div_ceil(size) }
    }

    pub fn grid_key(&mut self, code: KeyCode) {
        let Some(id) = self.grid_current() else { return self.go_board() };
        match code {
            KeyCode::Esc | KeyCode::Char('q' | 'g') => self.go_board(),
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('j') => self.grid_move(1),
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('k') => self.grid_move(-1),
            KeyCode::Down => self.grid_jump(true),
            KeyCode::Up => self.grid_jump(false),
            KeyCode::Char('J') => self.grid_file(id, 1),
            KeyCode::Char('K') => self.grid_file(id, -1),
            KeyCode::PageDown => self.grid_scroll_page(id, 1),
            KeyCode::PageUp => self.grid_scroll_page(id, -1),
            KeyCode::Enter => self.open_tile(id),
            KeyCode::Char('t') => self.do_terminal(id),
            KeyCode::Char('l') => self.confirm_land(id),
            KeyCode::Char('r') => self.do_rebase(id),
            KeyCode::Char(c @ '1'..='6') => self.pick_tile(usize::from(c as u8 - b'1')),
            _ => {}
        }
    }

    fn grid_move(&mut self, d: isize) {
        let len = self.grid.ids.len();
        let at = (self.grid_at() as isize + d).rem_euclid(len.max(1) as isize) as usize;
        if let Some(id) = self.grid.ids.get(at).copied() {
            self.select_row(id);
        }
    }

    fn grid_jump(&mut self, down: bool) {
        let page = self.grid_page();
        let tiles = rects(layout::chrome(self).body, page.ids.len());
        let Some(from) =
            page.ids.iter().position(|id| *id == self.selected).and_then(|i| tiles.get(i))
        else {
            return;
        };
        let mid = from.x + from.width / 2;
        let ahead = |r: &Rect| if down { r.y > from.y } else { r.y < from.y };
        let far = |r: &Rect| (r.y.abs_diff(from.y), (r.x + r.width / 2).abs_diff(mid));
        let to = tiles.iter().enumerate().filter(|(_, r)| ahead(r)).min_by_key(|(_, r)| far(r));
        if let Some((i, _)) = to {
            self.select_row(page.ids[i]);
        }
    }

    pub fn pick_tile(&mut self, i: usize) {
        if let Some(id) = self.grid_page().ids.get(i).copied() {
            self.select_row(id);
        }
    }

    pub fn click_tile(&mut self, i: usize) {
        match self.grid_page().ids.get(i).copied() {
            Some(id) if id == self.selected => self.open_tile(id),
            _ => self.pick_tile(i),
        }
    }

    fn open_tile(&mut self, id: RowId) {
        let file = self.tile_file(id);
        self.go_focus(id);
        self.file = file;
    }

    pub fn tile_file(&self, id: RowId) -> Option<String> {
        let r = self.row(id)?;
        let files = &r.summary.as_ref()?.files;
        let changed = |p: &&String| files.iter().any(|f| f.path == **p);
        let picked = self.grid.tiles.get(&id).and_then(|t| t.file.as_ref()).filter(changed);
        let edits = r.log.events.iter().rev().filter(|e| e.tool.as_deref() != Some("Read"));
        let live = || edits.filter_map(|e| e.path.as_ref()).find(changed);
        picked.or_else(live).or_else(|| files.first().map(|f| &f.path)).cloned()
    }

    fn grid_file(&mut self, id: RowId, d: isize) {
        let now = self.tile_file(id);
        let Some(files) = self.row(id).and_then(|r| r.summary.as_ref()).map(|s| &s.files) else {
            return;
        };
        let Some(at) = files.iter().position(|f| Some(&f.path) == now.as_ref()) else { return };
        let to = at.saturating_add_signed(d).min(files.len() - 1);
        let path = files[to].path.clone();
        self.grid.tiles.entry(id).or_default().file = Some(path);
    }

    pub fn tile_diff(&self, id: RowId, path: &str) -> Option<&[Line<'static>]> {
        let lines = &self.grid.tiles.get(&id)?.diff.get(&(id, path.to_string(), false))?.vs_base;
        let hunk = |l: &Line| l.spans.first().is_some_and(|s| s.content.starts_with("@@"));
        Some(&lines[lines.iter().position(hunk).unwrap_or(0)..])
    }

    pub fn tile_scroll(&self, id: RowId, path: &str) -> usize {
        let at = self.grid.tiles.get(&id).map(|t| &t.scrolled);
        at.filter(|(p, _)| p == path).map_or(0, |(_, n)| *n)
    }

    pub fn grid_scroll(&mut self, id: RowId, d: isize) {
        let Some(path) = self.tile_file(id) else { return };
        let len = self.tile_diff(id, &path).map_or(0, <[_]>::len);
        let max = len.saturating_sub(self.tile_room(id));
        let at = self.tile_scroll(id, &path).saturating_add_signed(d).min(max);
        self.grid.tiles.entry(id).or_default().scrolled = (path, at);
    }

    fn grid_scroll_page(&mut self, id: RowId, dir: isize) {
        self.grid_scroll(id, dir * self.tile_room(id).max(1) as isize);
    }

    fn tile_room(&self, id: RowId) -> usize {
        let page = self.grid_page();
        let tiles = rects(layout::chrome(self).body, page.ids.len());
        let rect = page.ids.iter().position(|i| *i == id).and_then(|i| tiles.get(i).copied());
        rect.map_or(0, |r| view::tile_room(self, id, r))
    }

    pub fn sync_grid(&mut self) {
        let ids = self.grid_page().ids;
        for (_, tile) in self.grid.tiles.iter_mut().filter(|(id, _)| !ids.contains(id)) {
            tile.diff.clear();
        }
        for id in ids {
            let Some(path) = self.tile_file(id) else { continue };
            let rev = self.row(id).map_or(0, |r| r.rev);
            let key = (id, path.clone(), false);
            let tile = self.grid.tiles.entry(id).or_default();
            if let Some(seq) = tile.diff.need(&key, rev, &mut self.seq) {
                self.push(Request::Diff { id, path, seq, split: false });
            }
        }
    }
}
