//! What a screen reader is told of the window: every control has a name and a
//! role that fits it.

use super::tests::{app, board};
use super::toolbar::Help;
use super::*;
use egui::accesskit::{HasPopup, Role, Toggled};
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};

/// The folder comes first, so that it goes last: the server waits for its
/// socket when the window closes.
struct Window {
    h: Harness<'static, BoardApp>,
    _dir: tempfile::TempDir,
}

impl Window {
    fn new() -> Self {
        let (board, dir) = board();
        let h = app(board, &dir.path().join("live.sock"));
        Self { h, _dir: dir }
    }

    fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.h.run();
    }

    /// Everything in the window that is not only there for layout.
    fn told(&self) -> Vec<(Role, String)> {
        fn walk(node: Node<'_>, told: &mut Vec<(Role, String)>) {
            let here = node.accesskit_node();
            if !here.is_hidden() {
                told.push((here.role(), here.label().unwrap_or_default()));
                node.children().for_each(|child| walk(child, told));
            }
        }
        let mut told = Vec::new();
        self.h.root().children().for_each(|n| walk(n, &mut told));
        told
    }

    /// Fail if a control has no words for a name, or no role. A menu may go by
    /// the name of the button it hangs from.
    fn check(&self, when: &str) {
        for (role, name) in self.told() {
            let control = matches!(
                role,
                Role::Button
                    | Role::TextInput
                    | Role::MultilineTextInput
                    | Role::ColorWell
                    | Role::Canvas
                    | Role::Dialog
                    | Role::Toolbar
                    | Role::Status
            );
            let words = name.chars().filter(|c| c.is_alphanumeric()).count() > 1;
            assert!(words || !control, "{role:?} {name:?}: {when}");
            assert_ne!(role, Role::Unknown, "{name:?}: {when}");
        }
    }

    fn has(&self, role: Role, name: &str) -> bool {
        self.told().contains(&(role, name.into()))
    }

    fn toggled(&self, name: &str) -> Option<Toggled> {
        self.h.get_by_label(name).accesskit_node().toggled()
    }
}

#[test]
fn the_bars_and_the_board_have_names() {
    for width in [360., 700., 1280.] {
        let mut w = Window::new();
        w.h.set_size(vec2(width, 700.));
        w.h.run();
        for tool in [Tool::Select, Tool::Pen] {
            w.h.state_mut().widget.tools.set_tool(tool);
            w.h.run();
            w.check(&format!("{width} wide, {tool:?}"));
        }
        assert!(w.has(Role::Toolbar, "Tools"));
        assert!(w.has(Role::Status, "Status"));
        assert!(w.has(Role::Canvas, "Board"));
        assert!(w.has(Role::Button, "Add images…"));
        assert!(w.has(Role::Button, "Size: 3 px"));
        w.h.state_mut().widget.tools.set_tool(Tool::Select);
        w.h.run();
    }
}

#[test]
fn a_comment_and_the_pane_have_names() {
    let mut w = Window::new();
    super::tests::begin_comment(&mut w.h);
    w.check("a new comment");
    assert!(w.has(Role::TextInput, "Comment"));
    w.h.event(Event::Text("Warmer".into()));
    w.h.run();
    w.click("Send");
    w.h.state_mut().toggle_pane();
    w.h.run();
    w.check("the pane");
    assert!(w.has(Role::Button, "Show You: Warmer"));
}

#[test]
fn only_what_stays_on_says_whether_it_is_on() {
    let w = Window::new();
    assert_eq!(w.toggled("Select"), Some(Toggled::True));
    assert_eq!(w.toggled("Pen"), Some(Toggled::False));
    assert_eq!(w.toggled("Grid"), Some(Toggled::False));
    for name in ["Undo", "Export PNG", "Zoom in", "Frame all", "Find"] {
        assert_eq!(w.toggled(name), None, "{name}");
    }
}

#[test]
fn the_menus_have_names() {
    let mut w = Window::new();
    {
        let menu = w.h.get_by_label("Board menu").accesskit_node();
        assert_eq!(menu.has_popup(), Some(HasPopup::Menu));
        let name = name_of(&lock(&w.h.state().board).root);
        assert_eq!(menu.description(), Some(name), "which board it is");
    }
    w.click("Board menu");
    w.check("board menu");
    assert!(w.has(Role::Button, "Save Ctrl S"));

    let mut w = Window::new();
    lock(&w.h.state().board).selection = vec![1, 2];
    w.click("Edit");
    w.check("edit menu");
    assert!(w.has(Role::Menu, "Edit the selection"));
    assert!(w.has(Role::Button, "Arrange"));
}

#[test]
fn the_dialogs_have_names() {
    let mut w = Window::new();
    w.h.state_mut().help = Some(Help::Shortcuts);
    w.h.run();
    w.check("shortcuts");
    assert!(w.has(Role::Dialog, "Keyboard shortcuts"));
    w.click("Close");
    w.click("Find");
    w.check("find");
    assert!(w.has(Role::Dialog, "Find"));

    let mut w = Window::new();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    lock(&w.h.state().board).after_save(move |_| {
        let _ = wait.recv();
    });
    lock(&w.h.state().board).request_save().unwrap();
    w.h.state_mut().start_leaving(Leaving::Close);
    w.h.run();
    w.check("closing");
    assert!(w.has(Role::Dialog, "Closing"));
    drop(go);
}

#[test]
fn a_note_being_typed_is_a_field_with_its_text_and_the_focus() {
    let mut w = Window::new();
    w.click("Note");
    let at = w.h.state().widget.rect().center() + vec2(100., 100.);
    w.h.hover_at(at);
    w.h.run();
    for pressed in [true, false] {
        w.h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    w.h.run();
    w.h.event(Event::Text("hello".into()));
    w.h.run();
    w.check("typing a note");
    let field = w.h.get_by_label("Note text");
    let field = field.accesskit_node();
    assert_eq!(field.role(), Role::MultilineTextInput);
    assert_eq!(field.value().as_deref(), Some("hello"));
    assert!(field.is_focused());
}
