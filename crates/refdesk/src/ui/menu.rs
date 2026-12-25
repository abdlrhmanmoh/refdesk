//! The right-click menu of the selection.

use super::actions::{Action, Chosen};
use super::toolbar::{MENU_ROOM, legible_keys};
use super::{BoardApp, lock, scrolled, width_for};
use egui::containers::menu::menu_style;
use egui::{Align, Button, Layout, PointerButton, Popup, PopupKind, Pos2, Ui};
use refdesk_core::{Pt, arrange::How};
use refdesk_engine::platform;
use refdesk_ui::{Command, Tool};

const ARRANGE: [(How, &str); 14] = [
    (How::ByName, "Sort by name"),
    (How::Row, "In a row"),
    (How::Column, "In a column"),
    (How::SameHeight, "Same height"),
    (How::SameWidth, "Same width"),
    (How::SameSize, "Same size"),
    (How::Left, "Align left"),
    (How::Right, "Align right"),
    (How::Top, "Align top"),
    (How::Bottom, "Align bottom"),
    (How::CenterX, "Align centers across"),
    (How::CenterY, "Align centers down"),
    (How::SpreadX, "Space evenly across"),
    (How::SpreadY, "Space evenly down"),
];

/// A right press waiting to see whether it is a click or a pan, and the menu.
#[derive(Default)]
pub(super) struct Menu {
    press: Option<Pos2>,
    /// Where the menu is open.
    pub(super) at: Option<Pos2>,
    /// The spot on the board that was clicked, if it opened that way.
    here: Option<Pt>,
    /// The item under that spot.
    on: Option<u64>,
    /// The locked item it is about, instead of the selection.
    locked: Option<u64>,
    /// Whether anything was selected when it opened.
    any: Option<bool>,
    /// Changes each time it opens, so that egui takes it for another menu: the
    /// click that opens it elsewhere does not close it, and it is measured anew.
    turn: bool,
}

/// What an entry asks for.
enum Pick {
    Ask,
    Comment,
    Command(Command),
    Action(Action),
}

impl Menu {
    /// Show the menu at a point, such as under the Edit button.
    pub(super) fn show_at(&mut self, at: Pos2) {
        self.at = Some(at);
        self.here = None;
        self.on = None;
        self.locked = None;
        self.any = None;
        self.turn = !self.turn;
    }

    /// Where a right click ended, if it was one: a right press that moved 4 px
    /// at most, as a right drag pans instead.
    fn clicked(&mut self, events: &[egui::Event], board: egui::Rect) -> Option<Pos2> {
        let mut clicked = None;
        for event in events {
            if let egui::Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    self.press = board.contains(*pos).then_some(*pos);
                } else if let Some(from) = self.press.take()
                    && from.distance(*pos) <= 4.
                {
                    clicked = Some(*pos);
                }
            }
        }
        clicked
    }
}

impl BoardApp {
    /// Open the menu on a right click and show it while it is open. `quiet`
    /// is while a text field is typing or the board is being left; `busy` is
    /// while a gesture is under way, whose press still has to be followed so
    /// that a right drag is told from a right click.
    pub(super) fn menu(&mut self, ctx: &egui::Context, quiet: bool, busy: bool) {
        if quiet {
            self.menu.at = None;
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        if let Some(at) = self.menu.clicked(&events, self.widget.rect())
            && !busy
        {
            self.open_menu(at);
        }
        let Some(at) = self.menu.at else {
            return;
        };
        let (chosen, unlocked) = {
            let board = lock(&self.board);
            let locked = |id| board.get(id).is_some_and(|i| i.locked);
            let unlocked = self.menu.locked.is_some_and(|id| !locked(id));
            (Chosen::of(&board), unlocked)
        };
        let any = chosen.count > 0;
        let fresh = self.menu.any.is_none();
        // A key can take away what the menu is about.
        if unlocked || *self.menu.any.get_or_insert(any) != any {
            self.menu.at = None;
            return;
        }
        if fresh {
            // The arrow keys go to the menu, and not on from the Edit button.
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        let (comments, can_ask) = (self.ai(), self.can_ask());
        let locked = self.menu.locked;
        let mut pick = None;
        let mut open = true;
        let id = egui::Id::unique(("item_menu", self.menu.turn));
        Popup::new(id, ctx.clone(), at, egui::LayerId::background())
            .kind(PopupKind::Menu)
            .layout(Layout::top_down_justified(Align::Min))
            .style(menu_style)
            .accessible_name(match (locked, any) {
                (Some(_), _) => "The locked item",
                (None, true) => "Edit the selection",
                (None, false) => "The board",
            })
            .open_bool(&mut open)
            .show(|ui| {
                ui.set_min_width(width_for(ui.ctx(), 200.));
                legible_keys(ui);
                scrolled(ui, MENU_ROOM, |ui| {
                    if can_ask {
                        let about = match any {
                            true => "Ask AI about this…",
                            false => "Ask AI here…",
                        };
                        if entry(ui, about, "/") {
                            pick = Some(Pick::Ask);
                        }
                    }
                    if comments {
                        if entry(ui, "Comment…", "") {
                            pick = Some(Pick::Comment);
                        }
                        ui.separator();
                    }
                    if let Some(id) = locked {
                        if entry(ui, "Unlock", "") {
                            pick = Some(Pick::Action(Action::Unlock(id)));
                        }
                    } else if any {
                        selection_entries(ui, &chosen, &mut pick);
                    } else {
                        for (what, name, keys) in [
                            (Command::AddImages, "Add images…", "Ctrl O"),
                            (Command::SelectAll, "Select all", "Ctrl A"),
                            (Command::Fit, "See everything", "F"),
                        ] {
                            if entry(ui, name, keys) {
                                pick = Some(Pick::Command(what));
                            }
                        }
                    }
                });
            });
        if !open || pick.is_some() {
            self.menu.at = None;
        }
        match pick {
            None => return,
            Some(Pick::Ask) => self.ask_at(at, self.menu.here, false),
            Some(Pick::Comment) => self.comment_here(),
            Some(Pick::Command(command)) => self.command(command),
            Some(Pick::Action(action)) => self.act(action),
        }
        // The board has been drawn already.
        ctx.request_repaint();
    }

    /// Begin a comment where the menu was opened, or from the Edit button on the
    /// first item that is selected.
    fn comment_here(&mut self) {
        let board = lock(&self.board);
        let first = board.selection.first().and_then(|id| board.get(*id));
        let (on, at) = match (self.menu.here, first) {
            (Some(here), _) => (self.menu.on, here),
            (None, Some(item)) => (Some(item.id), item.center()),
            (None, None) => (None, board.doc.view.center),
        };
        drop(board);
        self.new_comment(on, at);
    }

    /// Open the menu where the right click landed, taking the item under it
    /// alone unless it is already selected. A locked one is not selected: its
    /// menu only unlocks it. With nothing selected it is about the board.
    fn open_menu(&mut self, at: Pos2) {
        self.menu.show_at(at);
        let world = self.board_point(at);
        self.menu.here = Some(world);
        let mut board = lock(&self.board);
        let near = 5. / self.widget.area().zoom(board.doc.view);
        let mut items = board.doc.items.iter().rev();
        let under = items.find(|i| !i.hidden && i.hit(world, near));
        if let Some((id, locked)) = under.map(|i| (i.id, i.locked)) {
            self.menu.on = Some(id);
            self.menu.locked = locked.then_some(id);
            if !board.selection.contains(&id) {
                board.select(&[id], false);
            }
        }
        drop(board);
        self.widget.tools.set_tool(Tool::Select);
    }
}

fn act(pick: &mut Option<Pick>, action: Action) {
    *pick = Some(Pick::Action(action));
}

/// The entries for the selection, of which only those that apply are shown.
fn selection_entries(ui: &mut Ui, chosen: &Chosen, pick: &mut Option<Pick>) {
    let several = chosen.count > 1;
    if several {
        if entry(ui, "Tidy into rows", "Ctrl P") {
            act(pick, Action::Arrange(How::Tidy));
        }
        ui.menu_button("Arrange", |ui| {
            scrolled(ui, MENU_ROOM, |ui| {
                for (how, name) in ARRANGE {
                    let sizes = matches!(how, How::SameHeight | How::SameWidth | How::SameSize);
                    if sizes && chosen.media < 2 {
                        continue;
                    }
                    if matches!(how, How::Left | How::SpreadX) {
                        ui.separator();
                    }
                    if entry(ui, name, "") {
                        act(pick, Action::Arrange(how));
                    }
                }
            });
        });
        ui.separator();
    }
    if chosen.images > 0 {
        if chosen.count == 1 && entry(ui, "Crop", "C") {
            *pick = Some(Pick::Command(Command::Crop));
        }
        for (what, name, keys) in [
            (Action::Rotate, "Rotate", "T"),
            (Action::Mirror, "Mirror", "M"),
            (Action::Flip, "Flip upside down", "Shift M"),
        ] {
            if entry(ui, name, keys) {
                act(pick, what);
            }
        }
        ui.separator();
    }
    if chosen.images > 0 {
        let button = Button::new("Grayscale").shortcut_text(platform::keys("Alt G"));
        if ui.add(button.selected(chosen.gray)).clicked() {
            act(pick, Action::GrayImage);
        }
    }
    ui.separator();
    if entry(ui, "Lock", "L") {
        act(pick, Action::Lock);
    }
    if chosen.group || several {
        let name = if chosen.group { "Ungroup" } else { "Group" };
        if entry(ui, name, "Ctrl G") {
            act(pick, Action::Group);
        }
    }
    ui.separator();
    for (what, name, keys) in [
        (Action::Duplicate, "Duplicate", "Ctrl D"),
        (Action::Front, "Bring to front", "]"),
        (Action::Back, "Send to back", "["),
    ] {
        if entry(ui, name, keys) {
            act(pick, what);
        }
    }
    ui.separator();
    if entry(ui, "Save as picture…", "") {
        *pick = Some(Pick::Command(Command::ExportSelection));
    }
    if entry(ui, "Delete", "Del") {
        act(pick, Action::Delete);
    }
}

/// One menu entry with its keys, as in the board menu.
fn entry(ui: &mut Ui, name: &str, keys: &str) -> bool {
    let mut button = Button::new(name);
    if !keys.is_empty() {
        button = button.shortcut_text(platform::keys(keys));
    }
    ui.add(button).clicked()
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::app;
    use super::*;
    use egui::accesskit::Role;
    use egui::{Key, Modifiers, Vec2, vec2};
    use egui_kittest::kittest::{NodeT, Queryable};
    use egui_kittest::{Harness, Node};
    use refdesk_core::{Item, Picture, Rect, Shape, View};
    use refdesk_engine::board::Board;

    /// The folder comes first, so that it goes last: the server waits for its
    /// socket when the window closes.
    pub(in crate::ui) struct Window {
        pub(in crate::ui) h: Harness<'static, BoardApp>,
        _dir: tempfile::TempDir,
    }

    fn image(id: u64, name: &str, bounds: Rect) -> Item {
        let picture = Picture {
            asset: "a.png".into(),
            name: name.into(),
            ..Picture::default()
        };
        Item::new(id, Shape::Image(picture), bounds, "#ffffff", 1.)
    }

    fn note(id: u64, bounds: Rect) -> Item {
        let shape = Shape::Note {
            text: "a".into(),
            min_height: None,
        };
        Item::new(id, shape, bounds, "#ffe4a1", 16.)
    }

    const MIDDLE: [f64; 2] = [0., 0.];
    /// On each of the items 2, 3 and 4.
    const ON: [[f64; 2]; 3] = [[-120., -20.], [110., -30.], [-40., 130.]];

    impl Window {
        /// A large picture behind two small ones and a note.
        pub(in crate::ui) fn new() -> Self {
            Self::with(|_| {})
        }

        /// Changed by `edit`, saved and opened again.
        pub(in crate::ui) fn with(edit: impl FnOnce(&mut Vec<Item>)) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut board = Board::open(dir.path().to_owned()).unwrap();
            board
                .change(|items| {
                    items.push(image(1, "back", [-300., -200., 600., 400.]));
                    items.push(image(2, "b10", [-160., -60., 100., 80.]));
                    items.push(note(3, [60., -60., 100., 60.]));
                    items.push(image(4, "b2", [-80., 100., 80., 60.]));
                    edit(items);
                    Ok(())
                })
                .unwrap();
            drop(board);
            let mut board = Board::open(dir.path().to_owned()).unwrap();
            board.doc.view = View {
                center: [0., 0.],
                zoom: 1.,
            };
            let mut h = app(board, &dir.path().join("live.sock"));
            h.set_size(vec2(1280., 900.));
            h.run();
            Self { h, _dir: dir }
        }

        pub(in crate::ui) fn board<T>(&self, look: impl FnOnce(&mut Board) -> T) -> T {
            look(&mut lock(&self.h.state().board))
        }
        pub(in crate::ui) fn item(&self, id: u64) -> Item {
            self.board(|b| b.get(id).unwrap().clone())
        }
        pub(in crate::ui) fn selection(&self) -> Vec<u64> {
            let mut ids = self.board(|b| b.selection.clone());
            ids.sort_unstable();
            ids
        }
        pub(in crate::ui) fn select(&mut self, ids: &[u64]) {
            self.board(|b| b.selection = ids.to_vec());
            self.h.run();
        }

        pub(in crate::ui) fn at(&self, [x, y]: [f64; 2]) -> Pos2 {
            self.h.state().widget.rect().center() + vec2(x as f32, y as f32)
        }
        pub(in crate::ui) fn press(&self, pos: Pos2, button: PointerButton, pressed: bool) {
            self.h.event(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        pub(in crate::ui) fn click_at(&mut self, pos: Pos2, button: PointerButton) {
            self.h.hover_at(pos);
            self.h.run();
            self.press(pos, button, true);
            self.press(pos, button, false);
            self.h.run();
            // So that no two of them are a double click.
            self.h.run_steps(4);
        }
        pub(in crate::ui) fn click(&mut self, on: [f64; 2]) {
            self.click_at(self.at(on), PointerButton::Primary);
        }
        pub(in crate::ui) fn right_click(&mut self, on: [f64; 2]) {
            self.click_at(self.at(on), PointerButton::Secondary);
        }
        pub(in crate::ui) fn drag(&mut self, from: [f64; 2], by: Vec2) {
            let from = self.at(from);
            self.h.hover_at(from);
            self.h.run();
            self.press(from, PointerButton::Primary, true);
            self.h.hover_at(from + by * 0.5);
            self.h.hover_at(from + by);
            self.press(from + by, PointerButton::Primary, false);
            self.h.run();
        }
        pub(in crate::ui) fn key(&mut self, modifiers: Modifiers, key: Key) {
            self.h.key_press_modifiers(modifiers, key);
            self.h.run();
        }
        pub(in crate::ui) fn undo(&mut self) {
            self.key(Modifiers::COMMAND, Key::Z);
        }

        /// The buttons in the menus that are open, from the top.
        pub(in crate::ui) fn buttons(&self) -> Vec<(String, egui::Rect)> {
            fn walk(node: Node<'_>, inside: bool, found: &mut Vec<(String, egui::Rect)>) {
                let here = node.accesskit_node();
                if inside && here.role() == Role::Button {
                    found.push((here.label().unwrap_or_default(), node.rect()));
                }
                let inside = inside || here.role() == Role::Menu;
                node.children().for_each(|child| walk(child, inside, found));
            }
            let mut found = Vec::new();
            walk(self.h.root(), false, &mut found);
            found
        }
        pub(in crate::ui) fn entries(&self) -> Vec<String> {
            self.buttons().into_iter().map(|b| b.0).collect()
        }
        pub(in crate::ui) fn pick(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run();
        }
        /// Pick from a submenu of the selection's menu.
        pub(in crate::ui) fn pick_in(&mut self, menu: &str, name: &str) {
            self.pick("Edit");
            self.pick(menu);
            self.pick(name);
            assert!(self.h.state().menu.at.is_none(), "{name} closes the menu");
        }
        /// Do something, and see that one undo takes all of it back.
        pub(in crate::ui) fn one_step(&mut self, act: impl FnOnce(&mut Self)) -> Vec<Item> {
            let before = self.board(|b| b.doc.items.clone());
            act(self);
            let after = self.board(|b| b.doc.items.clone());
            assert_ne!(before, after);
            assert_eq!(self.h.state().error, None);
            self.undo();
            assert_eq!(before, self.board(|b| b.doc.items.clone()));
            after.to_vec()
        }
    }

    #[test]
    fn a_board_that_came_with_a_locked_item_can_be_unlocked() {
        let mut w = Window::with(|items| items[1].locked = true);
        w.select(&[3]);
        w.right_click(ON[0]);
        assert_eq!(w.entries(), ["Comment…", "Unlock"]);
        assert!(w.selection().is_empty());
        w.pick("Unlock");
        assert!(!w.item(2).locked);
        assert_eq!(w.selection(), [2]);
        assert!(w.h.state().menu.at.is_none());
        w.undo();
        assert!(w.item(2).locked);
        assert!(w.selection().is_empty(), "nothing locked is selected");
    }

    #[test]
    fn a_locked_group_is_unlocked_together() {
        let mut w = Window::new();
        w.select(&[2, 3]);
        w.key(Modifiers::COMMAND, Key::G);
        w.one_step(|w| w.key(Modifiers::NONE, Key::L));
        w.select(&[2, 3]);
        w.key(Modifiers::NONE, Key::L);
        w.right_click(ON[1]);
        w.one_step(|w| {
            w.pick("Unlock");
            assert_eq!(w.selection(), [2, 3]);
        });
    }

    #[test]
    fn what_lies_on_a_locked_background_is_reached_through_it() {
        let mut w = Window::new();
        w.click(MIDDLE);
        assert_eq!(w.selection(), [1]);
        w.pick("Edit");
        w.pick("Lock L");
        assert!(w.item(1).locked);
        assert!(w.selection().is_empty());

        w.click(ON[0]);
        assert_eq!(w.selection(), [2]);
        w.click(MIDDLE);
        assert!(w.selection().is_empty());
        // A box that starts on the background takes the items, not it.
        w.drag([-200., -100.], vec2(320., 130.));
        assert_eq!(w.selection(), [2, 3]);
        assert_eq!(w.item(1).bounds, [-300., -200., 600., 400.]);
        w.key(Modifiers::COMMAND, Key::A);
        assert_eq!(w.selection(), [2, 3, 4]);
        w.key(Modifiers::NONE, Key::Delete);
        assert_eq!(w.board(|b| b.doc.items.len()), 1);
        assert_eq!(w.h.state().error, None);
    }

    #[test]
    fn looking_at_a_locked_picture_does_not_select_it() {
        let mut w = Window::with(|items| {
            items[1].locked = true;
            items[3].locked = true;
        });
        let middle = |w: &Window| w.board(|b| b.doc.view.center);
        w.board(|b| b.focus(Some(2)).unwrap());
        assert!(w.selection().is_empty());
        // Stepping goes on from it all the same.
        let mut seen = Vec::new();
        for _ in 0..3 {
            w.key(Modifiers::NONE, Key::PageDown);
            seen.push(middle(&w));
        }
        assert_eq!(seen, [[0., 0.], [-110., -20.], [-40., 130.]]);
        assert!(w.selection().is_empty());
        w.board(|b| b.selection = vec![3]);
        w.board(|b| b.save_group("set").unwrap());
        w.board(|b| {
            b.change(|items| {
                items[2].locked = true;
                Ok(())
            })
        })
        .unwrap();
        assert!(w.selection().is_empty(), "locked by someone else");
        w.board(|b| b.focus_group("set").unwrap());
        assert!(w.selection().is_empty());
    }

    #[test]
    fn what_cannot_be_done_is_said_for_a_moment() {
        let mut w = Window::new();
        w.select(&[2]);
        w.key(Modifiers::COMMAND, Key::P);
        let hint = "Select two or more items first";
        assert!(w.h.query_by_label(hint).is_some());
        let now = w.h.ctx.input(|i| i.time);
        w.h.input_mut().time = Some(now + 3.);
        w.h.run();
        assert!(w.h.query_by_label(hint).is_none());
    }

    #[test]
    fn ctrl_g_groups_and_ungroups() {
        let mut w = Window::new();
        w.select(&[2, 3]);
        w.pick("Edit");
        assert!(w.entries().contains(&"Group Ctrl G".into()));
        w.pick("Group Ctrl G");
        let group = w.item(2).group;
        assert!(group.is_some() && w.item(3).group == group);
        // A click on one, also with the right button, is a click on all.
        w.click([200., 150.]);
        w.click(ON[0]);
        assert_eq!(w.selection(), [2, 3]);
        w.click([200., 150.]);
        w.right_click(ON[1]);
        assert_eq!(w.selection(), [2, 3]);
        assert!(w.entries().contains(&"Ungroup Ctrl G".into()));
        w.key(Modifiers::NONE, Key::Escape);

        w.click(ON[0]);
        let moved = w.one_step(|w| w.drag(ON[0], vec2(37., 220.)));
        for n in [1, 2] {
            let was = w.board(|b| b.doc.items[n].bounds);
            let by = [0, 1].map(|x| moved[n].bounds[x] - was[x]);
            assert!(by[0] > 30. && by[1] > 200., "{by:?}");
        }
        let copied = w.one_step(|w| w.key(Modifiers::COMMAND, Key::D));
        assert_eq!(copied.len(), 6);
        assert!(copied[4].group.is_some() && copied[4].group == copied[5].group);
        assert_ne!(copied[4].group, group);

        w.select(&[2, 3]);
        let apart = w.one_step(|w| w.key(Modifiers::COMMAND, Key::G));
        assert!(apart.iter().all(|i| i.group.is_none()));
        // With something else it becomes one larger group.
        w.select(&[2, 3, 4]);
        let larger = w.one_step(|w| w.key(Modifiers::COMMAND, Key::G));
        assert!(larger[1].group.is_some());
        assert!(larger[1..].iter().all(|i| i.group == larger[1].group));
    }

    #[test]
    fn a_group_is_resized_as_one() {
        let mut w = Window::new();
        w.select(&[2, 4]);
        w.key(Modifiers::COMMAND, Key::G);
        // The handle at the bottom right of the box around both.
        let after = w.one_step(|w| w.drag([4., 164.], vec2(80., 110.)));
        for (n, was) in [(1, 100.), (3, 80.)] {
            let k = after[n].bounds[2] / was;
            assert!((k - 1.5).abs() < 0.02, "{k}");
        }
    }

    #[test]
    fn grayscale_changes_all_pictures_that_are_selected() {
        let mut w = Window::new();
        let on = |w: &Window, name| {
            let node = w.h.get_by_label(name).accesskit_node();
            node.toggled() == Some(egui::accesskit::Toggled::True)
        };
        w.select(&[2, 3, 4]);
        w.pick("Edit");
        assert!(!on(&w, "Grayscale Alt G"));
        w.pick("Grayscale Alt G");
        let gray = |w: &Window| [1, 2, 3].map(|n| w.board(|b| b.doc.items[n].gray));
        assert_eq!(gray(&w), [true, false, true], "pictures only");
        assert!(!w.h.state().widget.gray, "not the whole board");
        w.select(&[2]);
        w.one_step(|w| w.key(Modifiers::ALT, Key::G));
        // Not all of them are, so all of them become.
        w.select(&[1, 2]);
        let after = w.one_step(|w| w.key(Modifiers::ALT, Key::G));
        assert!(after[0].gray && after[1].gray);
    }

    #[test]
    fn a_picture_is_flipped_upside_down() {
        let mut w = Window::new();
        w.select(&[2]);
        let shape = |item: &Item| {
            let p = item.picture().unwrap();
            (p.turns, p.mirror)
        };
        let after = w.one_step(|w| {
            w.pick("Edit");
            w.pick("Flip upside down Shift M");
        });
        assert_eq!(shape(&after[1]), (2, true));
        w.select(&[2]);
        let after = w.one_step(|w| w.key(Modifiers::SHIFT, Key::M));
        assert_eq!(shape(&after[1]), (2, true));
        w.select(&[2]);
        let after = w.one_step(|w| w.key(Modifiers::NONE, Key::M));
        assert_eq!(shape(&after[1]), (0, true));
    }

    #[test]
    fn several_are_arranged_from_plain_words() {
        let mut w = Window::new();
        w.select(&[2, 4]);
        let after = w.one_step(|w| w.pick_in("Arrange", "Align left"));
        assert_eq!(after[1].bounds[0], after[3].bounds[0]);
        w.select(&[2, 4]);
        let after = w.one_step(|w| w.pick_in("Arrange", "Sort by name"));
        let before = |a: &Item, b: &Item| {
            let ([ax, ay, ..], [bx, by, ..]) = (a.bounds, b.bounds);
            (ay, ax) < (by, bx)
        };
        assert!(before(&after[3], &after[1]), "2 comes before 10");
        w.select(&[2, 4]);
        w.pick("Edit");
        w.pick("Arrange");
        for (_, name) in ARRANGE {
            assert!(w.entries().contains(&name.into()), "{name}");
        }
        // Notes have no size to match.
        let mut w = Window::with(|items| items.push(note(5, [200., 0., 80., 60.])));
        w.select(&[3, 5]);
        w.pick("Edit");
        w.pick("Arrange");
        let names = w.entries();
        assert!(names.contains(&"In a row".into()));
        assert!(!names.iter().any(|n| n.starts_with("Same")), "{names:?}");
    }

    #[test]
    fn ctrl_p_with_nothing_selected_tidies_all_that_is_not_locked() {
        let mut w = Window::with(|items| items[0].locked = true);
        let after = w.one_step(|w| w.key(Modifiers::COMMAND, Key::P));
        assert_eq!(after[0], w.item(1));
        assert_eq!(after[1].bounds[1], after[3].bounds[1], "one row");
        assert_ne!(after[2], w.item(3));
        // One item is nothing to tidy, and no reason to complain.
        let mut w = Window::with(|items| items.truncate(1));
        let revision = w.board(|b| b.doc.revision);
        w.key(Modifiers::COMMAND, Key::P);
        assert_eq!(w.board(|b| b.doc.revision), revision);
        assert_eq!(w.h.state().error, None);
    }

    #[test]
    fn only_what_applies_is_in_the_menu() {
        let mut w = Window::new();
        w.right_click(ON[0]);
        let end = [
            "Duplicate Ctrl D",
            "Bring to front ]",
            "Send to back [",
            "Save as picture…",
            "Delete Del",
        ];
        let turn = ["Rotate T", "Mirror M", "Flip upside down Shift M"];
        let gray = "Grayscale Alt G";
        let picture = [&["Comment…", "Crop C"][..], &turn, &[gray, "Lock L"], &end];
        assert_eq!(w.entries(), picture.concat());
        w.right_click(ON[1]);
        let note = [&["Comment…", "Lock L"][..], &end];
        assert_eq!(w.entries(), note.concat());
        w.select(&[2, 3]);
        w.pick("Edit");
        let both = [
            &["Comment…", "Tidy into rows Ctrl P", "Arrange"][..],
            &turn,
            &[gray, "Lock L", "Group Ctrl G"],
            &end,
        ];
        assert_eq!(w.entries(), both.concat());
        w.key(Modifiers::NONE, Key::Escape);
        w.select(&[]);
        w.right_click([-400., -300.]);
        assert_eq!(
            w.entries(),
            [
                "Comment…",
                "Add images… Ctrl O",
                "Select all Ctrl A",
                "See everything F"
            ]
        );
    }

    #[test]
    fn the_menu_stays_on_screen_and_closes_when_done_with() {
        let mut w = Window::new();
        w.h.set_size(vec2(700., 560.));
        w.h.run();
        let screen = w.h.ctx.content_rect();
        let board = w.h.state().widget.rect().shrink(3.);
        for at in [
            board.left_top(),
            board.right_top(),
            board.left_bottom(),
            board.right_bottom(),
        ] {
            w.select(&[2, 3]);
            w.click_at(at, PointerButton::Secondary);
            w.pick("Arrange");
            let buttons = w.buttons();
            assert!(buttons.iter().any(|b| b.0 == ARRANGE[13].1));
            for (name, rect) in buttons {
                assert!(
                    screen.contains_rect(rect),
                    "{name} at {rect}, opened at {at}"
                );
            }
            w.key(Modifiers::NONE, Key::Escape);
            assert!(w.entries().is_empty());
        }
        // A click elsewhere closes it, and a right click opens it there.
        w.right_click(ON[0]);
        assert!(!w.entries().is_empty());
        w.right_click([200., 100.]);
        assert_eq!(w.selection(), [1]);
        assert!(!w.entries().is_empty());
        w.click([-250., 0.]);
        assert!(w.entries().is_empty());
        // So does a key that does what the menu offers.
        w.right_click(ON[1]);
        w.key(Modifiers::NONE, Key::L);
        assert!(w.item(3).locked);
        assert!(w.entries().is_empty());
    }

    #[test]
    fn the_menu_works_by_keyboard() {
        let mut w = Window::new();
        w.select(&[2, 4]);
        w.h.get_by_label("Edit").focus();
        w.h.run();
        w.key(Modifiers::NONE, Key::Enter);
        for _ in 0..3 {
            w.key(Modifiers::NONE, Key::ArrowDown);
        }
        w.key(Modifiers::NONE, Key::ArrowRight);
        w.key(Modifiers::NONE, Key::ArrowDown);
        let before = w.board(|b| b.doc.revision);
        w.key(Modifiers::NONE, Key::Enter);
        assert_eq!(w.board(|b| b.doc.revision), before + 1);
        assert!(w.entries().is_empty());
    }

    #[test]
    fn only_a_right_click_means_a_place_when_asking_an_ai() {
        let mut w = Window::new();
        let agent = refdesk_mcp::Agent {
            id: "cli".into(),
            name: "Terminal".into(),
            folder: None,
        };
        drop(w.h.state().company.enter(&agent, false));
        w.select(&[2]);
        w.pick("Edit");
        w.pick("Ask AI about this… /");
        let here = |w: &Window| w.h.query_by_label_contains("“Here” is the dot.").is_some();
        assert!(w.h.state().ask.is_open() && !here(&w));
        w.key(Modifiers::NONE, Key::Escape);
        w.right_click(ON[0]);
        w.pick("Ask AI about this… /");
        assert!(here(&w));
    }
}
