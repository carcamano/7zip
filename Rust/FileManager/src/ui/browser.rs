// ui/browser.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! The list of items in the current folder of an archive.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Key, Layout, Modifiers, Rect, Response, Role, Sense,
    Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetInfo, WidgetText, pos2, vec2,
};

use super::text;
use crate::engine::{Archive, NodeId, ROOT, Selection, Tree};

const ROW_HEIGHT: f32 = 24.0;
const SIZE_WIDTH: f32 = 84.0;
const DATE_WIDTH: f32 = 150.0;
const MARGIN: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Name,
    Size,
    Packed,
    Modified,
}

pub struct Browser {
    pub archive: Arc<Archive>,
    tree: Tree,
    folder: NodeId,
    /// The items of the folder in the order on the screen.
    rows: Vec<NodeId>,
    selection: HashSet<NodeId>,
    /// The row that the keyboard moves from, and the other end of a range.
    cursor: Option<usize>,
    anchor: Option<usize>,
    scroll_to_cursor: bool,
    offset: f32,
    sort: (Column, bool),
    rows_per_page: usize,
}

impl Browser {
    pub fn new(archive: Archive, tree: Tree) -> Self {
        let mut browser = Self {
            archive: Arc::new(archive),
            tree,
            folder: ROOT,
            rows: Vec::new(),
            selection: HashSet::new(),
            cursor: None,
            anchor: None,
            scroll_to_cursor: false,
            offset: 0.0,
            sort: (Column::Name, true),
            rows_per_page: 1,
        };
        browser.enter(ROOT);
        browser
    }

    pub fn name(&self) -> String {
        self.archive.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    /// The selected items as a request for the engine.
    pub fn selected(&self) -> Selection {
        let paths = self
            .rows
            .iter()
            .filter(|id| self.selection.contains(id))
            .map(|id| self.tree.node(*id).path.clone())
            .collect();
        Selection::Items { folder: self.tree.node(self.folder).path.clone(), paths }
    }

    fn enter(&mut self, folder: NodeId) {
        let previous = self.folder;
        self.folder = folder;
        self.selection.clear();
        self.rows = self.tree.node(folder).children.clone();
        self.sort_rows();
        // Coming back from a folder selects it, so the place is not lost.
        self.cursor = self.rows.iter().position(|id| *id == previous);
        self.anchor = self.cursor;
        self.selection.extend(self.cursor.map(|row| self.rows[row]));
        self.offset = 0.0;
        self.scroll_to_cursor = true;
    }

    fn sort_rows(&mut self) {
        let (column, ascending) = self.sort;
        let (tree, archive) = (&self.tree, &self.archive);
        let mut keyed: Vec<(String, NodeId)> =
            self.rows.iter().map(|id| (tree.node(*id).name().to_lowercase(), *id)).collect();
        keyed.sort_by(|(name_a, a), (name_b, b)| {
            let (node_a, node_b) = (tree.node(*a), tree.node(*b));
            let order = match column {
                Column::Name => Ordering::Equal,
                Column::Size => node_a.size.cmp(&node_b.size),
                Column::Packed => node_a.packed.cmp(&node_b.packed),
                Column::Modified => {
                    let date = |entry: Option<usize>| {
                        entry.map_or("", |index| archive.entries[index].modified.as_str())
                    };
                    date(node_a.entry).cmp(date(node_b.entry))
                }
            };
            let order = order.then_with(|| name_a.cmp(name_b));
            let order = if ascending { order } else { order.reverse() };
            // Folders come first in every order.
            node_b.is_dir.cmp(&node_a.is_dir).then(order)
        });
        self.rows = keyed.into_iter().map(|(_, id)| id).collect();
    }

    fn open_row(&mut self, row: usize) {
        if let Some(id) = self.rows.get(row).copied()
            && self.tree.node(id).is_dir
        {
            self.enter(id);
        }
    }

    fn go_up(&mut self) {
        if self.folder != ROOT {
            self.enter(self.tree.node(self.folder).parent);
        }
    }

    fn select(&mut self, row: usize, modifiers: Modifiers) {
        let id = self.rows[row];
        if modifiers.shift {
            let anchor = self.anchor.unwrap_or(row);
            self.selection = self.rows[anchor.min(row)..=anchor.max(row)].iter().copied().collect();
        } else {
            if modifiers.command {
                if !self.selection.remove(&id) {
                    self.selection.insert(id);
                }
            } else {
                self.selection = HashSet::from([id]);
            }
            self.anchor = Some(row);
        }
        self.cursor = Some(row);
    }

    /// Handles the keys of the list. Call it only if nothing else wants them.
    pub fn keyboard(&mut self, ctx: &egui::Context) {
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        // The keys with modifiers come first: a key without them also accepts Shift.
        if pressed(Modifiers::COMMAND, Key::ArrowUp) || pressed(Modifiers::NONE, Key::Backspace) {
            self.go_up();
            return;
        }
        if pressed(Modifiers::COMMAND, Key::A) {
            self.selection = self.rows.iter().copied().collect();
            return;
        }
        let open = pressed(Modifiers::COMMAND, Key::ArrowDown)
            || (ctx.memory(|memory| memory.focused().is_none())
                && pressed(Modifiers::NONE, Key::Enter));
        if open {
            if let Some(cursor) = self.cursor {
                self.open_row(cursor);
            }
            return;
        }
        if self.rows.is_empty() {
            return;
        }
        let page = self.rows_per_page as isize;
        for (key, step) in [
            (Key::ArrowDown, 1),
            (Key::ArrowUp, -1),
            (Key::PageDown, page),
            (Key::PageUp, -page),
            (Key::End, isize::MAX),
            (Key::Home, isize::MIN),
        ] {
            let extend = pressed(Modifiers::SHIFT, key);
            if extend || pressed(Modifiers::NONE, key) {
                let last = self.rows.len() as isize - 1;
                let row = match self.cursor {
                    Some(row) => (row as isize).saturating_add(step).clamp(0, last),
                    None if step == isize::MAX || (step < 0 && step != isize::MIN) => last,
                    None => 0,
                };
                let modifiers = if extend { Modifiers::SHIFT } else { Modifiers::NONE };
                self.select(row as usize, modifiers);
                self.scroll_to_cursor = true;
            }
        }
    }

    /// Shows the way from the top of the archive to the current folder.
    pub fn path_bar(&mut self, ui: &mut Ui) {
        let mut target = None;
        ui.horizontal(|ui| {
            let up = ui.add_enabled(self.folder != ROOT, egui::Button::new("↑").small());
            let up = up.on_hover_text(text::ENCLOSING_FOLDER);
            up.widget_info(|| {
                WidgetInfo::labeled(Role::Button, self.folder != ROOT, text::ENCLOSING_FOLDER)
            });
            if up.clicked() {
                target = Some(self.tree.node(self.folder).parent);
            }
            let mut way = vec![self.folder];
            while let Some(last) = way.last().copied().filter(|id| *id != ROOT) {
                way.push(self.tree.node(last).parent);
            }
            egui::ScrollArea::horizontal().stick_to_right(true).show(ui, |ui| {
                for (index, id) in way.iter().rev().enumerate() {
                    if index > 0 {
                        ui.weak("›");
                    }
                    let name = match *id {
                        ROOT => self.name(),
                        id => text::printable(self.tree.node(id).name()),
                    };
                    if ui.add(egui::Button::new(name).small().frame(false)).clicked() {
                        target = Some(*id);
                    }
                }
            });
        });
        if let Some(target) = target {
            self.enter(target);
        }
    }

    pub fn status(&self) -> String {
        if self.selection.is_empty() {
            let folder = self.tree.node(self.folder);
            return format!("{}, {}", text::items(self.rows.len()), text::size_text(folder.size));
        }
        let size = self.selection.iter().map(|id| self.tree.node(*id).size).sum();
        text::selected(self.selection.len(), size)
    }

    pub fn list(&mut self, ui: &mut Ui) {
        self.header(ui);
        if self.rows.is_empty() {
            ui.centered_and_justified(|ui| ui.weak(text::EMPTY_FOLDER));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let height = ui.available_height();
        self.rows_per_page = ((height / ROW_HEIGHT) as usize).saturating_sub(1).max(1);
        let mut area = egui::ScrollArea::vertical().id_salt(self.folder).auto_shrink(false);
        if std::mem::take(&mut self.scroll_to_cursor) {
            if let Some(cursor) = self.cursor {
                // Rows outside of the visible part do not exist, so the position is computed.
                let top = cursor as f32 * ROW_HEIGHT;
                self.offset = self.offset.clamp((top + ROW_HEIGHT - height).clamp(0.0, top), top);
            }
            area = area.vertical_scroll_offset(self.offset);
        }
        let mut opened = None;
        let output = area.show_rows(ui, ROW_HEIGHT, self.rows.len(), |ui, range| {
            for row in range {
                let response = self.row(ui, row);
                if response.double_clicked() {
                    opened = Some(row);
                } else if response.clicked() {
                    let modifiers = ui.input(|input| input.modifiers);
                    self.select(row, modifiers);
                }
            }
        });
        self.offset = output.state.clamped_offset().y;
        if let Some(row) = opened {
            self.open_row(row);
        }
    }

    /// Splits a row into the places for name, size, packed size and date.
    fn columns(rect: Rect) -> [Rect; 4] {
        let mut right = rect.right() - MARGIN;
        let mut take = |width: f32| {
            let column = Rect::from_x_y_ranges(right - width..=right, rect.y_range());
            right -= width + MARGIN;
            column
        };
        let date = take(DATE_WIDTH);
        let packed = take(SIZE_WIDTH);
        let size = take(SIZE_WIDTH);
        let name = Rect::from_x_y_ranges(rect.left() + MARGIN..=right, rect.y_range());
        [name, size, packed, date]
    }

    fn header(&mut self, ui: &mut Ui) {
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
        let titles = [
            (Column::Name, text::COLUMN_NAME),
            (Column::Size, text::COLUMN_SIZE),
            (Column::Packed, text::COLUMN_PACKED),
            (Column::Modified, text::COLUMN_MODIFIED),
        ];
        for ((column, title), place) in titles.into_iter().zip(Self::columns(rect)) {
            let (current, ascending) = self.sort;
            let mark = match (current == column, ascending) {
                (false, _) => "",
                (true, true) => " ↑",
                (true, false) => " ↓",
            };
            let align = if column == Column::Name { Align::Min } else { Align::Max };
            let layout = Layout::left_to_right(Align::Center).with_main_align(align);
            let button = egui::Button::new(egui::RichText::new(format!("{title}{mark}")).small())
                .frame(false);
            let response = ui
                .scope_builder(egui::UiBuilder::new().max_rect(place).layout(layout), |ui| {
                    if column == Column::Name {
                        ui.add(button)
                    } else {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(button))
                            .inner
                    }
                })
                .inner;
            if response.clicked() {
                self.sort = (column, current != column || !ascending);
                self.sort_rows();
                self.cursor = None;
                self.anchor = None;
            }
        }
        let color = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().hline(rect.x_range(), rect.bottom(), color);
    }

    fn row(&self, ui: &mut Ui, row: usize) -> Response {
        let id = self.rows[row];
        let node = self.tree.node(id);
        let entry = node.entry.map(|index| &self.archive.entries[index]);
        let selected = self.selection.contains(&id);
        // The arrow keys move between rows, so the Tab key does not have to visit each one.
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::CLICK);
        let name = text::printable(node.name());
        let encrypted = entry.is_some_and(|entry| entry.encrypted);
        let is_link = entry.is_some_and(|entry| entry.is_link);
        let size = if node.is_dir || entry.is_some_and(|entry| entry.size.is_some()) {
            text::size_text(node.size)
        } else {
            "–".into()
        };
        response.widget_info(|| {
            let mark = if encrypted { text::ENCRYPTED } else { "" };
            WidgetInfo::selected(Role::ListItem, true, selected, format!("{name}, {size} {mark}"))
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }

        let visuals = ui.visuals();
        let fill = if selected {
            visuals.selection.bg_fill
        } else if response.hovered() {
            visuals.widgets.hovered.bg_fill.gamma_multiply(0.35)
        } else if row % 2 == 1 {
            visuals.faint_bg_color
        } else {
            Color32::TRANSPARENT
        };
        let strong = if selected { Color32::WHITE } else { visuals.text_color() };
        let weak = if selected { Color32::WHITE } else { visuals.weak_text_color() };
        ui.painter().rect_filled(rect.shrink2(vec2(4.0, 0.0)), CornerRadius::same(5), fill);

        let [mut name_place, size_place, packed_place, date_place] = Self::columns(rect);
        let icon = Rect::from_center_size(
            pos2(name_place.left() + 8.0, rect.center().y),
            vec2(15.0, 13.0),
        );
        paint_icon(ui, icon, node.is_dir, is_link, encrypted, weak);
        name_place.min.x += 24.0;
        paint_text(ui, name_place, &name, strong, Align::Min);
        paint_text(ui, size_place, &size, weak, Align::Max);
        // In a solid archive the packed size is known only for a group of files.
        let packed = if node.packed == 0 && node.size > 0 {
            "–".into()
        } else {
            text::size_text(node.packed)
        };
        paint_text(ui, packed_place, &packed, weak, Align::Max);
        if let Some(entry) = entry {
            // Without the seconds.
            let date = entry.modified.get(..16).unwrap_or(&entry.modified);
            paint_text(ui, date_place, date, weak, Align::Max);
        }
        response
    }
}

fn paint_text(ui: &Ui, place: Rect, text: &str, color: Color32, align: Align) {
    let galley = WidgetText::from(text).color(color).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        place.width(),
        TextStyle::Body,
    );
    let x = match align {
        Align::Max => place.right() - galley.size().x,
        _ => place.left(),
    };
    ui.painter().galley(pos2(x, place.center().y - galley.size().y / 2.0), galley, color);
}

/// Draws a folder or a page. A link has a dashed look and an encrypted item has a filled dot.
fn paint_icon(ui: &Ui, place: Rect, dir: bool, link: bool, encrypted: bool, color: Color32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.2, color);
    let radius = CornerRadius::same(2);
    if dir {
        let tab = Rect::from_min_size(place.min, vec2(7.0, 4.0));
        let body = Rect::from_min_max(place.min + vec2(0.0, 2.0), place.max);
        painter.rect_filled(tab, radius, color.gamma_multiply(0.6));
        painter.rect(body, radius, color.gamma_multiply(0.35), stroke, StrokeKind::Inside);
    } else {
        let page = Rect::from_center_size(place.center(), vec2(10.0, 13.0));
        painter.rect_stroke(page, radius, stroke, StrokeKind::Inside);
        if link {
            painter.arrow(page.left_bottom() + vec2(3.0, -3.0), vec2(4.5, -5.0), stroke);
        }
    }
    if encrypted {
        painter.circle_filled(place.right_bottom() - vec2(3.0, 2.5), 3.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Entry;

    fn browser(items: &[(&str, u64)]) -> Browser {
        let entries = items.iter().map(|(path, size)| Entry {
            path: (*path).into(),
            size: Some(*size),
            ..Entry::default()
        });
        let archive = Archive { entries: entries.collect(), ..Archive::default() };
        let tree = Tree::new(&archive);
        Browser::new(archive, tree)
    }

    fn names(browser: &Browser) -> Vec<&str> {
        browser.rows.iter().map(|id| browser.tree.node(*id).name()).collect()
    }

    #[test]
    fn order_of_rows() {
        let mut browser = browser(&[("b", 1), ("C", 3), ("a", 2), ("z/file", 9)]);
        assert_eq!(names(&browser), ["z", "a", "b", "C"]);
        browser.sort = (Column::Size, false);
        browser.sort_rows();
        assert_eq!(names(&browser), ["z", "C", "a", "b"]);
    }

    #[test]
    fn selection_and_folders() {
        let mut browser = browser(&[("d/a", 1), ("d/b", 2), ("d/c", 3), ("e", 1)]);
        browser.open_row(0);
        browser.select(0, Modifiers::NONE);
        browser.select(2, Modifiers::COMMAND);
        let Selection::Items { folder, paths } = browser.selected() else { panic!() };
        assert_eq!((folder.as_str(), paths), ("d", vec!["d/a".to_owned(), "d/c".to_owned()]));
        browser.select(1, Modifiers::NONE);
        browser.select(2, Modifiers::SHIFT);
        assert_eq!(browser.status(), "2 items selected, 5 B");
        browser.go_up();
        // The folder that was left is selected.
        assert!(matches!(browser.selected(), Selection::Items { paths, .. } if paths == ["d"]));
    }
}
