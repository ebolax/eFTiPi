//! A file list, as FileZilla's local and remote panes: the directory's
//! path, then its entries in a table, sortable, with a selection, a context
//! menu, and dragging to the other side.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use egui::{Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};

use crate::compare::Mark;
use crate::format;
use crate::icons::{self, Icon};
use crate::theme;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub is_dir: bool,
    pub symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub permissions: Option<u32>,
    pub owner: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Name,
    Size,
    Modified,
    Permissions,
    Owner,
    Type,
}

// The inner rim and outer padding shared by drop highlighting and scrolling.
const DRAG_EDGE: f32 = 10.0;
const DRAG_PADDING: egui::Vec2 = egui::vec2(8.0, 4.0);

/// What dragging carries: entries of a pane's directory, by name.
#[derive(Debug, Clone)]
pub struct DragPayload {
    origin: Arc<()>,
    pub side: Side,
    pub names: Vec<String>,
}

/// What the user asked of a pane.
#[derive(Debug, Clone)]
pub enum Action {
    /// Into a subdirectory.
    Open(String),
    Up,
    Home,
    /// Asks for the Site Manager (from the empty remote side).
    SiteManager,
    /// To a path typed in.
    Navigate(String),
    Refresh,
    /// To the other side.
    Transfer(Vec<String>),
    /// Entries dragged here from the other side.
    Dropped(Vec<String>, Option<String>),
    /// Entries dropped on a folder in their own pane.
    Move(Vec<String>, String),
    Mkdir,
    Rename(String),
    Delete(Vec<String>),
    Permissions(Vec<String>),
    /// Opens local files with their associated app. Remote files are
    /// downloaded for the configured editor and watched for changes.
    Edit(String),
}

enum ScrollTarget {
    Top,
    Entry(usize),
    Menu,
}

pub struct Pane {
    pub side: Side,
    /// The directory shown, as text: a local path or a remote one.
    pub path: String,
    /// What the path field holds while it's edited.
    path_edit: String,
    pub rows: Vec<Row>,
    /// Shown instead of the rows, e.g. "Not connected".
    pub message: Option<String>,
    pub busy: bool,
    selected: BTreeSet<String>,
    /// Shift keeps the anchor fixed and moves the other end of the range.
    anchor: Option<usize>,
    cursor: Option<usize>,
    sort: SortBy,
    ascending: bool,
    pub filter: String,
    /// Directory comparison's marks, by name; empty when not comparing.
    pub marks: HashMap<String, Mark>,
    /// Whether keys act on this pane.
    pub focused: bool,
    /// Distinguish the same path on different tabs or connections during a drag.
    origin: Arc<()>,
    pub drop_folder: Option<String>,
    scroll_to: Option<ScrollTarget>,
    /// What's been typed to find an entry, and when.
    typed: String,
    typed_at: f64,
    /// Selected once the listing of the directory comes in.
    pub select_after: Option<String>,
}

impl Pane {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            path: String::new(),
            path_edit: String::new(),
            rows: Vec::new(),
            message: None,
            busy: false,
            selected: BTreeSet::new(),
            anchor: None,
            cursor: None,
            sort: SortBy::Name,
            ascending: true,
            filter: String::new(),
            marks: HashMap::new(),
            focused: false,
            origin: Arc::new(()),
            drop_folder: None,
            scroll_to: None,
            typed: String::new(),
            typed_at: 0.0,
            select_after: None,
        }
    }

    /// Shows `rows` of `path`. The selection stays for entries still there
    /// in the same directory.
    pub fn set_listing(&mut self, path: String, rows: Vec<Row>) {
        if path != self.path {
            self.origin = Arc::new(());
            self.selected.clear();
            self.set_anchor(None);
            self.filter.clear();
            self.scroll_to = Some(ScrollTarget::Top);
        } else {
            self.selected
                .retain(|name| rows.iter().any(|r| &r.name == name));
        }
        self.path_edit = path.clone();
        self.path = path;
        self.rows = rows;
        self.message = None;
        self.busy = false;
        self.sort_rows();
        if let Some(name) = self.select_after.take() {
            self.select(&name);
        }
    }

    /// Selects the entry `name` alone and scrolls to it.
    pub fn select(&mut self, name: &str) {
        let visible = self.visible();
        if let Some(position) = visible.iter().position(|&i| self.rows[i].name == name) {
            self.selected.clear();
            self.selected.insert(name.to_owned());
            self.set_anchor(Some(position));
            self.scroll_to = Some(ScrollTarget::Entry(position));
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = self.cursor;
        self.typed.clear();
    }

    /// The keys of a file list: arrows, Page Up/Down, Home/End (Shift
    /// extends the selection), Enter, and typing a name's start.
    pub fn keys(&mut self, ctx: &egui::Context) -> Vec<Action> {
        use egui::Key;
        let visible = self.visible();
        let mut actions = Vec::new();
        if self.message.is_some() {
            return actions;
        }
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::SHIFT, Key::F10)
                || i.consume_key(egui::Modifiers::CTRL, Key::Enter)
        }) {
            self.scroll_to = Some(ScrollTarget::Menu);
            ctx.request_repaint();
            return actions;
        }
        if visible.is_empty() {
            return actions;
        }
        let (moves, enter, space, typed, shift, command, time) = ctx.input(|i| {
            let mut moves: Vec<isize> = Vec::new();
            for (key, step) in [
                (Key::ArrowDown, 1),
                (Key::ArrowUp, -1),
                (Key::PageDown, 15),
                (Key::PageUp, -15),
                (Key::End, isize::MAX / 2),
                (Key::Home, -isize::MAX / 2),
            ] {
                if i.key_pressed(key) {
                    moves.push(step);
                }
            }
            let typed: String = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Text(t) if t != " " => Some(t.clone()),
                    _ => None,
                })
                .collect();
            (
                moves,
                i.key_pressed(Key::Enter),
                i.modifiers.is_none()
                    && i.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: Key::Space,
                                pressed: true,
                                repeat: false,
                                ..
                            }
                        )
                    }),
                typed,
                i.modifiers.shift,
                i.modifiers.command,
                i.time,
            )
        });
        let last = visible.len() as isize - 1;
        for step in moves {
            let from = self.cursor.map_or(-1, |a| a as isize);
            let to = if from < 0 && step > 0 {
                0
            } else {
                (from + step).clamp(0, last)
            } as usize;
            if command && step.abs() == 1 {
                if shift {
                    continue;
                }
                self.set_anchor(Some(to));
            } else if shift {
                self.extend_selection(to, command, &visible);
            } else {
                self.selected.clear();
                self.selected.insert(self.rows[visible[to]].name.clone());
                self.set_anchor(Some(to));
            }
            self.scroll_to = Some(ScrollTarget::Entry(to));
        }
        if space {
            let position = self.cursor.unwrap_or(0).min(visible.len() - 1);
            self.click(visible[position], egui::Modifiers::COMMAND, &visible);
            self.scroll_to = Some(ScrollTarget::Entry(position));
            self.typed.clear();
        }
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if !typed.is_empty() && !command {
            if time - self.typed_at > 1.0 {
                self.typed.clear();
            }
            self.typed_at = time;
            self.typed.push_str(&typed.to_lowercase());
            let found = visible
                .iter()
                .position(|&i| self.rows[i].name.to_lowercase().starts_with(&self.typed));
            if let Some(position) = found {
                let name = self.rows[visible[position]].name.clone();
                self.select(&name);
            }
        }
        if enter && self.selected.len() == 1 {
            let name = self.selected().remove(0);
            match self.row(&name) {
                Some(row) if row.is_dir => actions.push(Action::Open(name)),
                Some(_) => actions.push(Action::Transfer(vec![name])),
                None => {}
            }
        } else if enter && self.selected.len() > 1 {
            actions.push(Action::Transfer(self.selected()));
        }
        actions
    }

    pub fn clear(&mut self, message: impl Into<String>) {
        self.origin = Arc::new(());
        self.rows.clear();
        self.selected.clear();
        self.set_anchor(None);
        self.message = Some(message.into());
        self.busy = false;
    }

    pub fn selected(&self) -> Vec<String> {
        self.selected.iter().cloned().collect()
    }

    pub fn row(&self, name: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.name == name)
    }

    fn sort_rows(&mut self) {
        let (sort, ascending) = (self.sort, self.ascending);
        self.rows.sort_by(|a, b| {
            // Directories first, whichever way.
            let order = match sort {
                SortBy::Name => natural(&a.name, &b.name),
                SortBy::Size => a.size.cmp(&b.size),
                SortBy::Modified => a.modified.cmp(&b.modified),
                SortBy::Permissions => a.permissions.cmp(&b.permissions),
                SortBy::Owner => a.owner.cmp(&b.owner),
                SortBy::Type => icons::file_type(&a.name).cmp(&icons::file_type(&b.name)),
            }
            .then_with(|| natural(&a.name, &b.name));
            b.is_dir
                .cmp(&a.is_dir)
                .then(if ascending { order } else { order.reverse() })
        });
    }

    fn visible(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        (0..self.rows.len())
            .filter(|&i| filter.is_empty() || self.rows[i].name.to_lowercase().contains(&filter))
            .collect()
    }

    /// Draws the pane. `enabled` is false for the remote side while not
    /// connected; `empty` is then shown: a big icon, a message and maybe a
    /// button.
    pub fn ui(&mut self, ui: &mut Ui, title: &str, enabled: bool, row_pitch: f32) -> Vec<Action> {
        let mut actions = Vec::new();
        let remote = self.side == Side::Remote;
        // Title and tools.
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            let icon = if remote { Icon::Server } else { Icon::Computer };
            ui.add(icon.image(ui));
            ui.label(RichText::new(title).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let selection = self.selected();
                    let (transfer, tip) = if remote {
                        (Icon::Download, "Download the selection")
                    } else {
                        (Icon::Upload, "Upload the selection")
                    };
                    if ui
                        .add_enabled_ui(!selection.is_empty(), |ui| {
                            icons::icon_button(ui, transfer, tip)
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::Transfer(selection.clone()));
                    }
                    if ui
                        .add_enabled_ui(!selection.is_empty(), |ui| {
                            icons::icon_button(ui, Icon::Trash, "Delete the selection (Del)")
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::Delete(selection));
                    }
                    if icons::icon_button(ui, Icon::NewFolder, "Create directory").clicked() {
                        actions.push(Action::Mkdir);
                    }
                    ui.separator();
                    if icons::icon_button(ui, Icon::Refresh, "Refresh").clicked() {
                        actions.push(Action::Refresh);
                    }
                    if icons::icon_button(ui, Icon::Home, "Home directory").clicked() {
                        actions.push(Action::Home);
                    }
                    if icons::icon_button(ui, Icon::ArrowUp, "Parent directory (Backspace)")
                        .clicked()
                    {
                        actions.push(Action::Up);
                    }
                });
            });
        });
        // The path.
        ui.add_enabled_ui(enabled, |ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.path_edit)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin::symmetric(8, 4))
                    .hint_text(if remote { "Remote path" } else { "Local path" }),
            );
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                actions.push(Action::Navigate(self.path_edit.trim().to_owned()));
            } else if !edit.has_focus() && self.path_edit != self.path {
                self.path_edit = self.path.clone();
            }
        });
        ui.add_space(4.0);

        let footer_id = egui::Id::new(("pane-footer", remote));
        egui::Panel::bottom(footer_id)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(enabled && self.message.is_none(), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .hint_text("🔍 Filter")
                                .desired_width(140.0),
                        );
                    });
                    if self.busy {
                        ui.spinner();
                    }
                    if self.message.is_none() {
                        ui.weak(self.summary());
                    }
                    if !self.marks.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), legend);
                    }
                });
            });

        let stroke = if self.focused && enabled {
            egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.7))
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        };
        let frame = egui::Frame::NONE
            .fill(ui.visuals().extreme_bg_color)
            .stroke(stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::same(1));
        self.drop_folder = None;
        let external = self.side == Side::Remote
            && ui.input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty());
        let scroll = if enabled {
            drag_scroll(ui, ui.available_rect_before_wrap(), row_pitch, external)
        } else {
            0.0
        };
        let zone = frame.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            if let Some(message) = self.message.clone() {
                self.empty_state(ui, &message, enabled, &mut actions);
                return None;
            }
            egui::ScrollArea::horizontal()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.table(ui, enabled, row_pitch, scroll, external, &mut actions)
                })
                .inner
        });
        let payload = egui::DragAndDrop::payload::<DragPayload>(ui.ctx());
        if !external && payload.is_none() {
            return actions;
        };
        let copy = external || payload.as_ref().is_some_and(|p| p.side != self.side);
        let rect = zone.response.rect;
        // Reserve the rim for the current directory, even in an all-folder list.
        // Include the pane padding but never reach into the opposite pane.
        let on_edge = copy
            && ui
                .ctx()
                .rect_contains_pointer(ui.layer_id(), rect.expand2(DRAG_PADDING))
            && !ui
                .ctx()
                .rect_contains_pointer(ui.layer_id(), rect.shrink(DRAG_EDGE));
        if !enabled || !(on_edge || zone.response.contains_pointer()) {
            return actions;
        }

        let accent = egui::Stroke::new(2.0, theme::ACCENT);
        if let Some((name, row)) = zone.inner
            && !on_edge
        {
            self.drop_folder = Some(name);
            ui.painter()
                .rect_stroke(row, 3, accent, egui::StrokeKind::Inside);
        } else if copy {
            ui.painter()
                .rect_stroke(rect, 6, accent, egui::StrokeKind::Inside);
        }
        if let Some(payload) = payload
            && ui.input(|i| i.pointer.any_released())
        {
            egui::DragAndDrop::clear_payload(ui.ctx());
            if copy {
                actions.push(Action::Dropped(
                    payload.names.clone(),
                    self.drop_folder.take(),
                ));
            } else if let Some(folder) = self.drop_folder.take() {
                actions.push(Action::Move(payload.names.clone(), folder));
            }
        }
        actions
    }

    /// Instead of the rows: why there are none.
    fn empty_state(&self, ui: &mut Ui, message: &str, enabled: bool, actions: &mut Vec<Action>) {
        let remote = self.side == Side::Remote;
        let size = egui::TextStyle::Body.resolve(ui.style()).size + 1.5;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 70.0).max(8.0));
            let icon = if remote { Icon::Server } else { Icon::Computer };
            ui.add(
                icon.mono(ui.visuals().weak_text_color())
                    .fit_to_exact_size(egui::vec2(48.0, 48.0)),
            );
            ui.add_space(8.0);
            if self.busy {
                ui.horizontal(|ui| {
                    ui.add_space((ui.available_width() / 2.0 - 60.0).max(0.0));
                    ui.spinner();
                    ui.label(RichText::new(message).size(size));
                });
            } else {
                ui.label(RichText::new(message).size(size));
            }
            if remote && !enabled && !self.busy {
                ui.add_space(4.0);
                ui.weak("Connect with Quickconnect above, or open a saved site.");
                ui.add_space(10.0);
                if ui
                    .add(
                        theme::primary_button("Open Site Manager")
                            .min_size(egui::vec2(160.0, 28.0)),
                    )
                    .clicked()
                {
                    actions.push(Action::SiteManager);
                }
            }
        });
    }

    fn summary(&self) -> String {
        if !self.selected.is_empty() {
            let (files, dirs, size) = self.count(|r| self.selected.contains(&r.name));
            return format!(
                "Selected {}. Total size: {}",
                format::counts(files, dirs),
                format::size(size)
            );
        }
        let (files, dirs, size) = self.count(|_| true);
        format!(
            "{}. Total size: {}",
            format::counts(files, dirs),
            format::size(size)
        )
    }

    fn count(&self, include: impl Fn(&Row) -> bool) -> (usize, usize, u64) {
        self.rows
            .iter()
            .filter(|r| include(r))
            .fold((0, 0, 0), |(f, d, s), r| {
                if r.is_dir {
                    (f, d + 1, s)
                } else {
                    (f + 1, d, s + r.size)
                }
            })
    }

    fn table(
        &mut self,
        ui: &mut Ui,
        enabled: bool,
        row_pitch: f32,
        scroll: f32,
        external: bool,
        actions: &mut Vec<Action>,
    ) -> Option<(String, egui::Rect)> {
        let visible = self.visible();
        let text_height = ui.text_style_height(&egui::TextStyle::Body);
        let remote = self.side == Side::Remote;
        let columns = if remote {
            REMOTE_COLUMNS
        } else {
            LOCAL_COLUMNS
        };
        let id = egui::Id::new(("file-column-ratios", remote));
        let widths = table_widths(ui, id, columns);
        let origin = ui.cursor().min;
        let mut table = TableBuilder::new(ui)
            .id_salt(("pane", remote))
            .striped(true)
            .auto_shrink(false)
            .sense(Sense::click_and_drag())
            .cell_layout(Layout::left_to_right(Align::Center));
        let has_parent = !self.path.trim_end_matches('/').is_empty();
        let offset = usize::from(has_parent);
        let mut open_directory = false;
        let mut menu_row = None;
        table = match self.scroll_to.take() {
            Some(ScrollTarget::Top) => table.vertical_scroll_offset(0.0),
            Some(ScrollTarget::Entry(position)) => table.scroll_to_row(position + offset, None),
            Some(ScrollTarget::Menu) if enabled => {
                let selected = |&i: &usize| self.selected.contains(&self.rows[i].name);
                menu_row = self
                    .cursor
                    .filter(|&pos| visible.get(pos).is_some_and(selected))
                    .or_else(|| visible.iter().position(selected))
                    .map(|pos| pos + offset);
                if let Some(row) = menu_row {
                    // Virtualized rows may appear only after scrolling.
                    self.scroll_to = Some(ScrollTarget::Menu);
                    table.scroll_to_row(row, None)
                } else {
                    open_directory = true;
                    table
                }
            }
            _ => table,
        };
        for &width in &widths {
            table = table.column(Column::exact(width));
        }
        let mut sort_clicked = None;
        let headers = &[
            ("Name", SortBy::Name),
            ("Size", SortBy::Size),
            ("Type", SortBy::Type),
            ("Modified", SortBy::Modified),
            ("Permissions", SortBy::Permissions),
            ("Owner/Group", SortBy::Owner),
        ][..columns.len()];
        let (sort, ascending) = (self.sort, self.ascending);
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        let mut double: Option<usize> = None;
        let mut context: Option<usize> = None;
        let mut up = false;
        let mut dragged: Option<(usize, egui::Response)> = None;
        let selected = &self.selected;
        let rows = &self.rows;
        let marks = &self.marks;
        let side = self.side;
        let mut focused_row = None;
        let mut hovered_folder = None;
        let mut drop_target = |response: &egui::Response, name: &str| {
            if enabled
                && ((external && response.contains_pointer())
                    || response
                        .dnd_hover_payload::<DragPayload>()
                        .is_some_and(|payload| {
                            payload.side != side
                                || (Arc::ptr_eq(&payload.origin, &self.origin)
                                    && !payload.names.iter().any(|n| n == name))
                        }))
            {
                hovered_folder = Some((name.to_owned(), response.interact_rect));
            }
        };
        let mut body = table
            .header(text_height + 10.0, |mut header| {
                for (title, by) in headers {
                    header.col(|ui| {
                        if *by == SortBy::Name {
                            // Other headers start half a column gap after their divider.
                            ui.add_space(ui.spacing().item_spacing.x * 0.5);
                        }
                        let response = ui.add(
                            egui::Label::new(RichText::new(*title).strong())
                                .sense(Sense::click())
                                .selectable(false),
                        );
                        if sort == *by {
                            // A small triangle after the title.
                            let r = response.rect;
                            let c = egui::pos2(r.right() + 8.0, r.center().y);
                            let (dy, w) = (if ascending { -2.5 } else { 2.5 }, 3.5);
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![
                                    egui::pos2(c.x - w, c.y - dy),
                                    egui::pos2(c.x + w, c.y - dy),
                                    egui::pos2(c.x, c.y + dy),
                                ],
                                ui.visuals().text_color(),
                                egui::Stroke::NONE,
                            ));
                        }
                        if response.clicked() {
                            sort_clicked = Some(*by);
                        }
                    });
                }
            })
            .body(|mut body| {
                // Keep room for the 16 pt icons even at the tightest spacing.
                let height = row_pitch - body.ui_mut().spacing().item_spacing.y;
                let row_height = height.max(text_height).max(16.0);
                body.ui_mut().spacing_mut().item_spacing.y = row_pitch - row_height;
                body.rows(row_height, visible.len() + offset, |mut row| {
                    let open = menu_row == Some(row.index());
                    if open {
                        self.scroll_to = None;
                    }
                    if has_parent && row.index() == 0 {
                        row.col(|ui| {
                            ui.add(Icon::FolderUp.image(ui));
                            ui.add(egui::Label::new("..").selectable(false));
                        });
                        for _ in 1..headers.len() {
                            row.col(|_| {});
                        }
                        let response = row.response();
                        drop_target(&response, "..");
                        if response.double_clicked() {
                            up = true;
                        }
                        if enabled {
                            response.context_menu(|ui| menu(ui, side, &[], false, false, actions));
                        }
                        return;
                    }
                    let index = visible[row.index() - offset];
                    let entry = &rows[index];
                    let mark = marks.get(&entry.name).copied();
                    row.set_selected(selected.contains(&entry.name));
                    row.col(|ui| {
                        tint(ui, mark);
                        let icon = if entry.is_dir {
                            Icon::Folder
                        } else {
                            Icon::for_file(&entry.name)
                        };
                        let image = ui.add(icon.image(ui));
                        if entry.symlink {
                            icons::paint_link_badge(ui, image.rect);
                        }
                        let name_text = format::truncate_middle(&entry.name, 60);
                        let mut name = RichText::new(name_text);
                        if entry.name.starts_with('.') {
                            name = name.color(ui.visuals().weak_text_color());
                        }
                        ui.add(egui::Label::new(name).selectable(false));
                    });
                    row.col(|ui| {
                        tint(ui, mark);
                        if !entry.is_dir {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(format::size_exact(entry.size))
                                        .selectable(false),
                                );
                            });
                        }
                    });
                    row.col(|ui| {
                        tint(ui, mark);
                        let kind = if entry.is_dir {
                            "Directory".to_owned()
                        } else {
                            icons::file_type(&entry.name)
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(kind).color(ui.visuals().weak_text_color()),
                            )
                            .selectable(false),
                        );
                    });
                    row.col(|ui| {
                        tint(ui, mark);
                        ui.add(egui::Label::new(format::time(entry.modified)).selectable(false));
                    });
                    row.col(|ui| {
                        tint(ui, mark);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format::permissions(entry))
                                    .monospace()
                                    .color(ui.visuals().weak_text_color()),
                            )
                            .selectable(false),
                        );
                    });
                    if remote {
                        row.col(|ui| {
                            tint(ui, mark);
                            ui.add(egui::Label::new(&entry.owner).selectable(false));
                        });
                    }
                    let response = row.response();
                    if enabled && self.focused && self.cursor == Some(row.index() - offset) {
                        focused_row = Some(response.rect);
                    }
                    if entry.is_dir {
                        drop_target(&response, &entry.name);
                    }
                    if response.double_clicked() {
                        double = Some(index);
                    } else if response.clicked() {
                        clicked = Some((index, response.ctx.input(|i| i.modifiers)));
                    }
                    if response.secondary_clicked() {
                        context = Some(index);
                    }
                    if enabled {
                        // The selection, or this entry if it isn't in it.
                        let targets = if selected.contains(&entry.name) {
                            selected.iter().cloned().collect()
                        } else {
                            vec![entry.name.clone()]
                        };
                        let opens = targets.len() == 1 && entry.is_dir;
                        row_menu(&response, open).show(|ui| {
                            menu(ui, side, &targets, opens, open, actions);
                        });
                    }
                    // Scrolling can reuse this row for a different entry during a drag.
                    if response.drag_started() {
                        dragged = Some((index, response));
                    }
                });
            });

        if let Some(rect) = focused_row {
            ui.painter().with_clip_rect(body.inner_rect).rect_stroke(
                rect,
                2,
                egui::Stroke::new(1.0, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        if scroll != 0.0 {
            let max = (body.content_size.y - body.inner_rect.height()).max(0.0);
            let next = (body.state.offset.y + scroll).clamp(0.0, max);
            if next != body.state.offset.y {
                body.state.offset.y = next;
                body.state.store(ui.ctx(), body.id);
                ui.request_repaint();
            }
        }

        // A keyboard directory menu must also work at root with no empty space.
        if enabled {
            let popup = egui::Popup::menu(&ui.response())
                .id(body.id.with("directory-menu"))
                .at_position(body.inner_rect.left_top())
                .open_memory(open_directory.then_some(egui::SetOpenCommand::Bool(true)));
            popup.show(|ui| menu(ui, side, &[], false, open_directory, actions));
        }

        // Empty space below the rows has the same directory menu as "..".
        let mut empty = body.inner_rect;
        empty.min.y += body.content_size.y;
        if enabled && empty.is_positive() {
            ui.interact(empty, body.id.with("empty"), Sense::click())
                .context_menu(|ui| menu(ui, side, &[], false, false, actions));
        }

        column_dividers(ui, id, origin, columns, widths);

        if let Some(by) = sort_clicked {
            if self.sort == by {
                self.ascending = !self.ascending;
            } else {
                self.sort = by;
                self.ascending = true;
            }
            self.sort_rows();
        }
        if !enabled {
            return None;
        }
        if up {
            actions.push(Action::Up);
        }
        if let Some((index, modifiers)) = clicked {
            self.click(index, modifiers, &visible);
        }
        // A right click or a drag on an entry outside the selection is on
        // that entry alone.
        for index in context.into_iter().chain(dragged.as_ref().map(|(i, _)| *i)) {
            if !self.selected.contains(&self.rows[index].name) {
                self.selected.clear();
                self.selected.insert(self.rows[index].name.clone());
                self.set_anchor(visible.iter().position(|&i| i == index));
            }
        }
        if let Some((_, response)) = dragged {
            response.dnd_set_drag_payload(DragPayload {
                origin: self.origin.clone(),
                side: self.side,
                names: self.selected(),
            });
        }
        if let Some(index) = double {
            let row = &self.rows[index];
            if row.is_dir {
                actions.push(Action::Open(row.name.clone()));
            } else {
                actions.push(Action::Transfer(vec![row.name.clone()]));
            }
        }
        hovered_folder
    }

    fn set_anchor(&mut self, position: Option<usize>) {
        self.anchor = position;
        self.cursor = position;
    }

    fn extend_selection(&mut self, to: usize, additive: bool, visible: &[usize]) {
        let start = self.anchor.filter(|&pos| pos < visible.len()).unwrap_or(to);
        self.anchor = Some(start);
        self.cursor = Some(to);
        if !additive {
            self.selected.clear();
        }
        for &i in &visible[start.min(to)..=start.max(to)] {
            self.selected.insert(self.rows[i].name.clone());
        }
    }

    fn click(&mut self, index: usize, modifiers: egui::Modifiers, visible: &[usize]) {
        let position = visible.iter().position(|&i| i == index);
        let name = self.rows[index].name.clone();
        if modifiers.shift
            && let Some(position) = position
        {
            self.extend_selection(position, modifiers.command, visible);
            return;
        }
        if modifiers.command {
            if !self.selected.remove(&name) {
                self.selected.insert(name);
            }
        } else {
            self.selected.clear();
            self.selected.insert(name);
        }
        self.set_anchor(position);
    }

    pub fn select_all(&mut self) {
        let visible = self.visible();
        self.selected = visible.iter().map(|&i| self.rows[i].name.clone()).collect();
    }
}

/// The background of a compared entry.
fn tint(ui: &Ui, mark: Option<Mark>) {
    let Some(mark) = mark else { return };
    let (r, g, b) = mark_rgb(mark);
    let rect = ui.max_rect().expand2(egui::vec2(4.0, 2.0));
    ui.painter()
        .rect_filled(rect, 0, egui::Color32::from_rgba_unmultiplied(r, g, b, 48));
}

fn mark_rgb(mark: Mark) -> (u8, u8, u8) {
    match mark {
        Mark::Only => (0xe0, 0xaa, 0x1c),
        Mark::Newer => (0x36, 0xa8, 0x5f),
        Mark::Different => (0xe2, 0x50, 0x4a),
    }
}

/// What comparison's colors mean.
fn legend(ui: &mut Ui) {
    for (mark, label) in [
        (Mark::Different, "Other size"),
        (Mark::Newer, "Newer"),
        (Mark::Only, "Only here"),
    ] {
        ui.weak(label);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
        let (r, g, b) = mark_rgb(mark);
        ui.painter()
            .rect_filled(rect, 2, egui::Color32::from_rgb(r, g, b));
    }
}

/// egui disables wheel scrolling while a widget is dragged. Route the wheel
/// to just the list under the pointer and give it priority over edge scrolling.
fn drag_scroll(ui: &Ui, rect: egui::Rect, row_pitch: f32, external: bool) -> f32 {
    if !external && !egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx())
        || !ui
            .ctx()
            .rect_contains_pointer(ui.layer_id(), rect.expand2(DRAG_PADDING))
    {
        return 0.0;
    }
    ui.input_mut(|i| {
        if !i.pointer.primary_down() && i.raw.hovered_files.is_empty() {
            return 0.0;
        }
        let wheel = std::mem::take(&mut i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            return -wheel;
        }
        let Some(pos) = i.pointer.interact_pos() else {
            return 0.0;
        };
        let step = row_pitch * 3.0 * i.stable_dt.min(0.05);
        if pos.y < rect.top() + DRAG_EDGE {
            -step
        } else if pos.y > rect.bottom() - DRAG_EDGE {
            step
        } else {
            0.0
        }
    })
}

fn row_menu(response: &egui::Response, open: bool) -> egui::Popup<'_> {
    let popup = egui::Popup::context_menu(response);
    if open {
        egui::Popup::open_id(&response.ctx, popup.get_id());
    }
    // Keyboard-opened popups have no stored pointer position.
    if popup.is_open()
        && !response.secondary_clicked()
        && egui::Popup::position_of_id(&response.ctx, popup.get_id()).is_none()
    {
        popup.at_position(response.interact_rect.left_bottom())
    } else {
        popup
    }
}

/// The context menu of entries (`targets`), or of the directory when
/// there are none.
fn menu(
    ui: &mut Ui,
    side: Side,
    targets: &[String],
    opens: bool,
    focus_first: bool,
    actions: &mut Vec<Action>,
) {
    let any = !targets.is_empty();
    let (transfer_icon, transfer) = match side {
        Side::Local => (Icon::Upload, "Upload"),
        Side::Remote => (Icon::Download, "Download"),
    };
    let mut enabled = Vec::new();
    let mut item = |ui: &mut Ui, icon: Icon, label: &str, on: bool, action: Action| {
        let button = icons::menu_button(ui, icon, label, on);
        if on {
            enabled.push(button.id);
        }
        if button.clicked() {
            // Return must not also confirm a dialog opened by this action.
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            actions.push(action);
            ui.close();
        }
    };
    ui.set_min_width(190.0);
    item(
        ui,
        transfer_icon,
        transfer,
        any,
        Action::Transfer(targets.to_vec()),
    );
    if opens {
        item(
            ui,
            Icon::Folder,
            "Open",
            true,
            Action::Open(targets[0].clone()),
        );
    } else if targets.len() == 1 {
        let label = match side {
            Side::Local => "Open with the system's app",
            Side::Remote => "View/Edit",
        };
        item(
            ui,
            Icon::External,
            label,
            true,
            Action::Edit(targets[0].clone()),
        );
    }
    ui.separator();
    item(ui, Icon::NewFolder, "Create directory", true, Action::Mkdir);
    item(ui, Icon::Refresh, "Refresh", true, Action::Refresh);
    ui.separator();
    let rename = targets.first().cloned().unwrap_or_default();
    item(
        ui,
        Icon::Edit,
        "Rename",
        targets.len() == 1,
        Action::Rename(rename),
    );
    if side == Side::Remote {
        item(
            ui,
            Icon::Lock,
            "File permissions…",
            any,
            Action::Permissions(targets.to_vec()),
        );
    }
    item(
        ui,
        Icon::Trash,
        "Delete",
        any,
        Action::Delete(targets.to_vec()),
    );

    if focus_first {
        ui.memory_mut(|m| m.request_focus(enabled[0]));
    } else if let Some(index) = ui.memory(|m| enabled.iter().position(|&id| m.has_focus(id))) {
        let step = ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                Some(1)
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                Some(enabled.len() - 1)
            } else {
                None
            }
        });
        if let Some(step) = step {
            ui.memory_mut(|m| {
                // Override egui's geometric navigation so focus stays in the menu.
                m.move_focus(egui::FocusDirection::None);
                m.request_focus(enabled[(index + step) % enabled.len()]);
            });
        }
    }
}

/// Names in "natural" order: `file2` before `file10`, case aside.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek(), b.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().filter(|c| c.is_ascii_digit()) {
                        n.push(*c);
                        it.next();
                    }
                    n
                };
                let (x, y) = (number(&mut a), number(&mut b));
                let (xt, yt) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let order = xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt));
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x
                    .to_lowercase()
                    .cmp(y.to_lowercase())
                    .then_with(|| x.cmp(y));
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

// Default share and minimum usable width in points, in header order.
const LOCAL_COLUMNS: &[(f32, f32)] = &[
    (43.0, 112.0),
    (14.0, 82.0),
    (12.0, 58.0),
    (16.0, 114.0),
    (15.0, 82.0),
];
const REMOTE_COLUMNS: &[(f32, f32)] = &[
    (38.0, 112.0),
    (10.0, 82.0),
    (11.0, 58.0),
    (15.0, 114.0),
    (11.0, 82.0),
    (15.0, 94.0),
];

pub(crate) fn table_widths(ui: &Ui, id: egui::Id, columns: &[(f32, f32)]) -> Vec<f32> {
    let ratios = ui.data_mut(|data| data.get_persisted::<Vec<f32>>(id));
    let gap = ui.spacing().item_spacing.x;
    let available = ui.available_width() - gap * (columns.len() - 1) as f32;
    column_widths(columns, ratios.as_deref(), available)
}

fn column_widths(columns: &[(f32, f32)], saved: Option<&[f32]>, mut space: f32) -> Vec<f32> {
    let saved =
        saved.filter(|r| r.len() == columns.len() && r.iter().all(|x| x.is_finite() && *x > 0.0));
    let weight = |i: usize| saved.map_or(columns[i].0, |r| r[i]);
    let mut widths = vec![0.0; columns.len()];
    // Pin undersized columns, then redistribute the remaining space. When
    // even the minima don't fit, the surrounding scroll area handles overflow.
    loop {
        let free = (0..columns.len()).filter(|&i| widths[i] == 0.0);
        let total: f32 = free.clone().map(weight).sum();
        if total == 0.0 {
            break;
        }
        let scale = space / total;
        if let Some(i) = free.clone().find(|&i| weight(i) * scale < columns[i].1) {
            widths[i] = columns[i].1;
            space -= widths[i];
        } else {
            for (i, width) in widths.iter_mut().enumerate() {
                if *width == 0.0 {
                    *width = weight(i) * scale;
                }
            }
            break;
        }
    }
    widths
}

// Shrink the nearest neighbor first, continuing past columns at their minimum.
fn resize_columns(columns: &[(f32, f32)], widths: &mut [f32], divider: usize, delta: f32) {
    let mut remaining = delta.abs();
    let mut transfer = |from: usize, to: usize| {
        let amount = remaining.min(widths[from] - columns[from].1);
        widths[from] -= amount;
        widths[to] += amount;
        remaining -= amount;
    };
    if delta > 0.0 {
        for i in divider + 1..columns.len() {
            transfer(i, divider);
        }
    } else {
        for i in (0..=divider).rev() {
            transfer(i, divider + 1);
        }
    }
}

pub(crate) fn column_dividers(
    ui: &mut Ui,
    id: egui::Id,
    origin: egui::Pos2,
    columns: &[(f32, f32)],
    widths: Vec<f32>,
) {
    let gap = ui.spacing().item_spacing.x;
    let mut x = origin.x - gap * 0.5;
    let bottom = ui.min_rect().bottom();
    for i in 0..widths.len() - 1 {
        x += widths[i] + gap;
        let line = [egui::pos2(x, origin.y), egui::pos2(x, bottom)];
        let hit = egui::Rect::from_two_pos(line[0], line[1]).expand2(egui::vec2(
            ui.style().interaction.resize_grab_radius_side,
            0.0,
        ));
        let response = ui
            .interact(hit, id.with(i), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeColumn);
        let widgets = &ui.visuals().widgets;
        let stroke = if response.dragged() {
            widgets.active.bg_stroke
        } else if response.hovered() {
            widgets.hovered.bg_stroke
        } else {
            widgets.noninteractive.bg_stroke
        };
        ui.painter().line_segment(line, stroke);
        if response.double_clicked() {
            ui.data_mut(|data| data.remove::<Vec<f32>>(id));
            ui.ctx().request_repaint();
        } else if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let mut resized = widths.clone();
            resize_columns(columns, &mut resized, i, pos.x - x);
            if resized != widths {
                let total: f32 = resized.iter().sum();
                for width in &mut resized {
                    *width /= total;
                }
                ui.data_mut(|data| data.insert_persisted(id, resized));
                ui.ctx().request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_until_the_minimum_widths_require_scrolling() {
        for columns in [LOCAL_COLUMNS, REMOTE_COLUMNS] {
            let minimum: f32 = columns.iter().map(|c| c.1).sum();
            for space in [240.0, minimum, minimum + 50.0, 940.0, 1800.0] {
                let mut widths = column_widths(columns, None, space);
                for delta in [0.0, 2000.0, -2000.0] {
                    resize_columns(columns, &mut widths, 2, delta);
                    assert!(
                        widths
                            .iter()
                            .zip(columns)
                            .all(|(width, column)| *width >= column.1)
                    );
                    assert!((widths.iter().sum::<f32>() - space.max(minimum)).abs() < 0.01);
                }
            }
        }
    }

    fn row(name: &str, is_dir: bool, size: u64) -> Row {
        Row {
            name: name.into(),
            is_dir,
            symlink: false,
            size,
            modified: None,
            permissions: None,
            owner: String::new(),
        }
    }

    #[test]
    fn sorts_directories_first_naturally() {
        let mut pane = Pane::new(Side::Local);
        pane.set_listing(
            "/x".into(),
            vec![
                row("file10", false, 1),
                row("b", true, 0),
                row("File2", false, 5),
                row("A", true, 0),
            ],
        );
        let names: Vec<_> = pane.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["A", "b", "File2", "file10"]);
        pane.sort = SortBy::Size;
        pane.ascending = false;
        pane.sort_rows();
        let names: Vec<_> = pane.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["b", "A", "File2", "file10"]);
    }

    #[test]
    fn selection_survives_a_refresh() {
        let mut pane = Pane::new(Side::Remote);
        pane.set_listing("/x".into(), vec![row("a", false, 1), row("b", false, 1)]);
        let visible = pane.visible();
        pane.click(0, egui::Modifiers::NONE, &visible);
        pane.click(1, egui::Modifiers::SHIFT, &visible);
        assert_eq!(pane.selected(), ["a", "b"]);
        pane.set_listing("/x".into(), vec![row("b", false, 1)]);
        assert_eq!(pane.selected(), ["b"]);
        pane.set_listing("/y".into(), vec![row("b", false, 1)]);
        assert!(pane.selected().is_empty());
    }
}
