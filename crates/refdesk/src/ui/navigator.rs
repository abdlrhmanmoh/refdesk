//! Finding things on the board, and saving views and sets: one dialog over the
//! board, as the navigator of the GTK editor. What GTK calls a group is a set
//! here, because items can also be grouped to move together.
//!
//! The list follows the board, which an AI can change meanwhile. The choice is
//! an identity, never a row number: what was chosen is acted on, or nothing is.

use super::{BoardApp, EngineSource, lock};
use anyhow::{Result, ensure};
use egui::{Id, Key, Modifiers, vec2};
use refdesk_core::{Item, Shape, View, document::Navigation};
use refdesk_engine::board::Board;
use refdesk_ui::{BoardWidget, Tool};
use std::{collections::BTreeSet, sync::Arc};

#[cfg(test)]
mod tests;

/// The height of one result.
const ROW: f32 = 22.;
const WIDTH: f32 = 460.;

/// What can be gone to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Target {
    View(String),
    /// A saved set, or the folder of sets below a path.
    Set(String),
    Item(u64),
}

struct Hit {
    target: Target,
    /// A name the person saved, which can be removed.
    saved: bool,
    /// The row's text.
    label: String,
    /// The whole label, in lower case.
    search: String,
}

impl Hit {
    fn new(target: Target, saved: bool, kind: &str, name: &str) -> Self {
        let full = format!("{kind}    {name}").replace(['\n', '\r', '\0'], " ");
        Self {
            target,
            saved,
            search: full.to_lowercase(),
            label: shortened(full),
        }
    }
}

/// Cut out of the middle, as in GTK: the end of a path names the file.
fn shortened(label: String) -> String {
    const HEAD: usize = 40;
    const TAIL: usize = 20;
    let length = label.chars().count();
    if length <= HEAD + TAIL + 1 {
        return label;
    }
    let head = label.chars().take(HEAD);
    head.chain(['…'])
        .chain(label.chars().skip(length - TAIL))
        .collect()
}

/// Saved views, then sets with the folders above them, then images and notes.
fn entries(board: &Board) -> Vec<Hit> {
    let nav = &board.doc.navigation;
    let mut hits = Vec::with_capacity(board.doc.items.len());
    for name in nav.views.keys() {
        hits.push(Hit::new(Target::View(name.clone()), true, "View", name));
    }
    let mut paths = BTreeSet::new();
    for path in nav.groups.keys() {
        paths.insert(path.as_str());
        for (end, _) in path.match_indices('/') {
            paths.insert(&path[..end]);
        }
    }
    for path in paths {
        let saved = nav.groups.contains_key(path);
        let kind = if saved { "Set" } else { "Folder" };
        hits.push(Hit::new(Target::Set(path.to_owned()), saved, kind, path));
    }
    for item in board.doc.items.iter() {
        let (kind, name) = match &item.shape {
            Shape::Image(p) => ("Image", p.source.as_ref().unwrap_or(&p.name)),
            Shape::Note { text, .. } => ("Note", text),
            _ => continue,
        };
        let kind = format!("{kind} #{}", item.id);
        hits.push(Hit::new(Target::Item(item.id), false, &kind, name));
    }
    hits
}

fn exists(board: &Board, target: &Target) -> bool {
    match target {
        Target::View(name) => board.doc.navigation.views.contains_key(name),
        Target::Set(path) => {
            let below = format!("{path}/");
            let mut paths = board.doc.navigation.groups.keys();
            paths.any(|p| p == path || p.starts_with(&below))
        }
        Target::Item(id) => board.get(*id).is_some(),
    }
}

fn sorted(ids: &[u64]) -> Vec<u64> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids
}

enum Action {
    Go(Target),
    Remove(Target),
    SaveView,
    SaveSet,
}

pub(super) struct Navigator {
    /// What the list was built from.
    items: Arc<Vec<Item>>,
    navigation: Arc<Navigation>,
    hits: Vec<Hit>,
    /// The positions in `hits` that match the query.
    found: Vec<usize>,
    query: String,
    chosen: Option<Target>,
    /// The name to save under.
    name: String,
    /// The view and the selection that saving means: those the person had
    /// here, not ones an AI has put in their place since.
    view: View,
    selection: Vec<u64>,
    error: Option<String>,
    /// How far down the list is scrolled.
    scroll: f32,
    /// The choice has moved and has to be brought into sight.
    reveal: bool,
    /// Not drawn yet: keys pressed so far opened the dialog.
    fresh: bool,
}

impl Navigator {
    fn new(board: &Board) -> Self {
        let mut new = Self {
            items: board.doc.items.clone(),
            navigation: board.doc.navigation.clone(),
            hits: entries(board),
            found: Vec::new(),
            query: String::new(),
            chosen: None,
            name: String::new(),
            view: board.doc.view,
            selection: sorted(&board.selection),
            error: None,
            scroll: 0.,
            // egui remembers where the last list was scrolled to.
            reveal: true,
            fresh: true,
        };
        new.filter();
        new.chosen = new.first();
        new
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        let hits = self.hits.iter().enumerate();
        self.found = hits
            .filter(|(_, hit)| hit.search.contains(&query))
            .map(|(n, _)| n)
            .collect();
    }

    fn first(&self) -> Option<Target> {
        self.found.first().map(|&n| self.hits[n].target.clone())
    }

    /// Where the choice is in the list.
    fn at(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.found
            .iter()
            .position(|&n| self.hits[n].target == *chosen)
    }

    /// Build the list again if the board has changed.
    fn follow(&mut self, board: &Board) {
        if Arc::ptr_eq(&self.items, &board.doc.items)
            && Arc::ptr_eq(&self.navigation, &board.doc.navigation)
        {
            return;
        }
        self.items = board.doc.items.clone();
        self.navigation = board.doc.navigation.clone();
        self.hits = entries(board);
        self.filter();
        // Not on to a neighbor: Enter may be on its way.
        if self.chosen.is_some() && self.at().is_none() {
            self.chosen = None;
            self.error = Some("What you had chosen is no longer in the list.".into());
        }
    }

    fn step(&mut self, by: isize) {
        let Some(last) = self.found.len().checked_sub(1) else {
            return;
        };
        let to = self
            .at()
            .map_or(0, |n| n.saturating_add_signed(by).min(last));
        self.chosen = Some(self.hits[self.found[to]].target.clone());
        self.error = None;
        self.reveal = true;
    }

    /// Draw the dialog's contents; `selected` items are selected on the board.
    fn ui(&mut self, ui: &mut egui::Ui, selected: usize) -> Option<Action> {
        let screen = ui.ctx().content_rect();
        ui.set_width(WIDTH.min(screen.width() - 32.));
        // A blinking caret would keep an idle window drawing.
        ui.visuals_mut().text_cursor.blink = false;
        let mut action = None;
        let search = search_field();
        let fresh = std::mem::take(&mut self.fresh);
        if fresh || ui.memory(|m| m.focused().is_none()) {
            ui.memory_mut(|m| m.request_focus(search));
        }
        // Taken before the field, which would move its caret with the arrows.
        let (mut by, mut enter) = (0, false);
        if !fresh && ui.memory(|m| m.has_focus(search)) {
            ui.input_mut(|i| {
                let down = i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown);
                let up = i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp);
                by = down as isize - up as isize;
                enter = i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id(search)
                .hint_text("Find images, notes, sets or saved views…")
                .desired_width(f32::INFINITY),
        );
        name_for_screen_readers(ui, search, "Search the board");
        if field.changed() {
            self.filter();
            self.chosen = self.first();
            self.error = None;
            self.scroll = 0.;
            self.reveal = true;
        }
        if by != 0 {
            self.step(by);
        }
        if enter {
            action = self.chosen.clone().map(Action::Go);
        }

        self.list(ui, screen.height(), &mut action);

        let removable = self.at().is_some_and(|n| self.hits[self.found[n]].saved);
        ui.horizontal(|ui| {
            ui.label(match self.found.len() {
                0 => "No matches".into(),
                1 => "1 result".into(),
                n => format!("{n} results"),
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let go = egui::Button::new("Go to");
                if ui.add_enabled(self.chosen.is_some(), go).clicked() {
                    action = self.chosen.clone().map(Action::Go);
                }
                let hint = keys("Remove the saved name only, not its contents. Undo with Ctrl Z.");
                if removable && ui.button("Remove").on_hover_text(hint).clicked() {
                    action = self.chosen.clone().map(Action::Remove);
                }
            });
        });
        ui.separator();
        let name = ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .hint_text("New name, e.g. Lighting or People/Hands")
                .desired_width(f32::INFINITY),
        );
        name_for_screen_readers(ui, name.id, "New name");
        if name.changed() {
            self.error = None;
        }
        ui.horizontal(|ui| {
            if ui.button("Save current view").clicked() {
                action = Some(Action::SaveView);
            }
            let set = egui::Button::new(format!("Save selection as set ({selected})"));
            if ui
                .add_enabled(selected > 0, set)
                .on_hover_text("Use / for sets inside sets.")
                .on_disabled_hover_text("Select items before opening Find.")
                .clicked()
            {
                action = Some(Action::SaveSet);
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        action
    }

    /// The results, of which only the rows in sight are drawn.
    fn list(&mut self, ui: &mut egui::Ui, screen: f32, action: &mut Option<Action>) {
        let height = (screen - 240.).clamp(3. * ROW, 12. * ROW);
        let mut area = egui::ScrollArea::vertical()
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink(false);
        if std::mem::take(&mut self.reveal) {
            let step = ROW + ui.spacing().item_spacing.y;
            let top = self.at().unwrap_or(0) as f32 * step;
            self.scroll = self.scroll.clamp(top + ROW - height, top).max(0.);
            area = area.vertical_scroll_offset(self.scroll);
        }
        let mut clicked = None;
        let shown = area.show_rows(ui, ROW, self.found.len(), |ui, rows| {
            for &n in &self.found[rows] {
                let hit = &self.hits[n];
                let chosen = self.chosen.as_ref() == Some(&hit.target);
                let response = row(ui, hit, chosen);
                if response.clicked() {
                    // The second click of two goes only where the first one
                    // chose, in case the list has moved in between. egui calls
                    // it a third one if another row was clicked just before.
                    if chosen && (response.double_clicked() || response.triple_clicked()) {
                        *action = Some(Action::Go(hit.target.clone()));
                    }
                    clicked = Some(hit.target.clone());
                }
            }
        });
        self.scroll = shown.state.clamped_offset().y;
        if clicked.is_some() {
            self.chosen = clicked;
            self.error = None;
            // Typing and Enter carry on from the search field.
            ui.memory_mut(|m| m.request_focus(search_field()));
            ui.ctx().request_repaint();
        }
    }

    /// Do `action` on the board, and return what to tell the person.
    fn act(
        &mut self,
        board: &mut Board,
        widget: &mut BoardWidget,
        error: &mut Option<String>,
        action: Action,
    ) -> Result<Option<&'static str>> {
        if let Action::Go(target) | Action::Remove(target) = &action {
            ensure!(exists(board, target), "That is no longer on the board.");
        }
        Ok(match action {
            Action::Go(Target::Item(id)) => {
                widget.visit(&mut EngineSource { board, error }, id);
                None
            }
            Action::Go(Target::View(name)) => {
                board.recall_view(&name)?;
                widget.forget_return();
                widget.tools.set_tool(Tool::Select);
                None
            }
            Action::Go(Target::Set(path)) => {
                board.focus_group(&path)?;
                widget.forget_return();
                widget.tools.set_tool(Tool::Select);
                None
            }
            Action::Remove(Target::View(name)) => {
                board.remove_view(&name)?;
                Some("Saved name removed")
            }
            Action::Remove(Target::Set(path)) => {
                board.remove_group(&path)?;
                Some("Saved name removed")
            }
            // Items have no saved name.
            Action::Remove(Target::Item(_)) => None,
            Action::SaveView => {
                let now = board.doc.view;
                if (now.center, now.zoom) != (self.view.center, self.view.zoom) {
                    self.view = now;
                    anyhow::bail!(
                        "The view changed while this was open. Press again to save it as it is now."
                    );
                }
                board.save_view(&self.name)?;
                Some("View saved")
            }
            Action::SaveSet => {
                let now = sorted(&board.selection);
                if now != self.selection {
                    self.selection = now;
                    anyhow::bail!(
                        "The selection changed while this was open. Press again to save it."
                    );
                }
                board.save_group(&self.name)?;
                Some("Set saved")
            }
        })
    }
}

fn search_field() -> Id {
    Id::unique("navigator_search")
}

/// The fields have only a hint, which is gone once something is typed.
fn name_for_screen_readers(ui: &egui::Ui, id: Id, name: &str) {
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_label(name));
}

/// One result. Its id is its target's, so that a click stays with what was
/// pressed when the list changes under the pointer.
fn row(ui: &mut egui::Ui, hit: &Hit, chosen: bool) -> egui::Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let id = Id::unique(("navigator_row", &hit.target));
    let response = ui.interact(rect, id, egui::Sense::CLICK);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &hit.label));
    let visuals = ui.style().interact_selectable(&response, chosen);
    if chosen || response.hovered() {
        ui.painter()
            .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    }
    let text = egui::WidgetText::from(hit.label.as_str()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width() - 8.,
        egui::TextStyle::Button,
    );
    let at = egui::pos2(rect.left() + 4., rect.center().y - text.size().y / 2.);
    ui.painter().galley(at, text, visuals.text_color());
    response
}

/// Key names as the platform has them.
pub(super) fn keys(text: &str) -> String {
    if cfg!(target_os = "macos") {
        text.replace("Ctrl", "Cmd")
    } else {
        text.into()
    }
}

impl BoardApp {
    /// Ctrl+F, taken before anything else reads this frame's keys.
    pub(super) fn find_key(&mut self, ctx: &egui::Context) {
        if !ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            return;
        }
        if self.navigator.is_some() {
            ctx.memory_mut(|m| m.request_focus(search_field()));
        } else {
            self.find();
        }
    }

    /// Open the dialog, unless something is under way on the board.
    pub(super) fn find(&mut self) {
        if self.leaving.is_some() || self.may_close || self.widget.busy() {
            return;
        }
        if self.widget.editing() || self.widget.tools.tool() == Tool::Crop {
            self.toast.show("Finish the current edit before navigating");
        } else {
            self.navigator = Some(Navigator::new(&lock(&self.board)));
        }
    }

    pub(super) fn navigator_dialog(&mut self, ctx: &egui::Context) {
        let Some(navigator) = &mut self.navigator else {
            return;
        };
        let selected = {
            let board = lock(&self.board);
            navigator.follow(&board);
            board.selection.len()
        };
        let mut action = None;
        let shown = egui::Modal::new(Id::unique("navigator"))
            .show(ctx, |ui| action = navigator.ui(ui, selected));
        if shown.should_close() {
            self.navigator = None;
            ctx.request_repaint();
        } else if let Some(action) = action {
            let mut board = lock(&self.board);
            match navigator.act(&mut board, &mut self.widget, &mut self.error, action) {
                Ok(done) => {
                    self.navigator = None;
                    if let Some(done) = done {
                        self.toast
                            .show(keys(&format!("{done}   ·   Ctrl Z to undo")));
                    }
                }
                Err(e) => navigator.error = Some(format!("{e:#}")),
            }
            // The board above has been drawn already.
            ctx.request_repaint();
        }
    }
}
