//! Keyboard shortcuts, the same in every shell. Escape and tool keys are the
//! widget's (`BoardWidget::command`); the rest belong to the shell.

use crate::tools::Tool;
use egui::Key;
use refdesk_core::arrange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Tool(Tool),
    Escape,
    /// Accept what is being done, such as a crop.
    Enter,
    /// Start cropping the selected image, or apply the crop under way.
    Crop,
    SelectAll,
    Undo,
    Redo,
    Delete,
    Save,
    Fit,
    /// Frame the selection.
    FocusSelection,
    Duplicate,
    Rotate,
    Mirror,
    /// Mirror from top to bottom.
    Flip,
    Lock,
    /// Group the selection, or take it apart if it is one group.
    Group,
    /// Show the selected images in grayscale, or in color again.
    GrayImage,
    Front,
    Back,
    Arrange(arrange::How),
    ZoomIn,
    ZoomOut,
    /// Back to 100%.
    Actual,
    /// The next (true) or previous image in the stack.
    StepImage(bool),
    /// Back to where looking at an image started.
    Return,
    Grid,
    Gray,
    New,
    Open,
    SaveAs,
    AddImages,
    AddFolder,
    Export,
    /// The selected items as a picture. In the menu only.
    ExportSelection,
}

/// A key that went down.
struct Press {
    key: Key,
    /// As they were then: a quick Ctrl+Z can be over before the frame begins.
    modifiers: egui::Modifiers,
    repeat: bool,
}

impl Press {
    fn of(event: &egui::Event) -> Option<Self> {
        match *event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } => Some(Self {
                key,
                modifiers,
                repeat,
            }),
            _ => None,
        }
    }
    fn key_pressed(&self, key: Key) -> bool {
        self.key == key
    }
}

/// The commands pressed this frame, in order; none while `typing` in a text field.
pub fn commands(ctx: &egui::Context, typing: bool) -> Vec<Command> {
    if typing {
        return vec![];
    }
    let pressed: Vec<Press> = ctx.input(|i| i.events.iter().filter_map(Press::of).collect());
    let of = |i: Press| {
        let (command, shift, alt) = (i.modifiers.command, i.modifiers.shift, i.modifiers.alt);
        let plain = !command && !alt;
        // It changes the shape each time, so a key held down counts once.
        let rect = i.key == Key::R && !i.repeat;
        [
            (Command::Escape, i.key_pressed(Key::Escape)),
            (Command::Tool(Tool::Select), plain && i.key_pressed(Key::V)),
            (Command::Tool(Tool::Hand), plain && i.key_pressed(Key::H)),
            (Command::Tool(Tool::Pen), plain && i.key_pressed(Key::P)),
            (Command::Tool(Tool::Arrow), plain && i.key_pressed(Key::A)),
            (Command::Tool(Tool::Rect), plain && rect),
            (Command::Tool(Tool::Eraser), plain && i.key_pressed(Key::E)),
            (Command::Tool(Tool::Note), plain && i.key_pressed(Key::N)),
            (Command::Tool(Tool::Picker), plain && i.key_pressed(Key::I)),
            (Command::Crop, plain && i.key_pressed(Key::C)),
            (Command::Enter, i.key_pressed(Key::Enter)),
            (Command::SelectAll, command && i.key_pressed(Key::A)),
            (Command::Undo, command && !shift && i.key_pressed(Key::Z)),
            (
                Command::Redo,
                command && (i.key_pressed(Key::Y) || shift && i.key_pressed(Key::Z)),
            ),
            (
                Command::Delete,
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            ),
            (Command::Save, command && !shift && i.key_pressed(Key::S)),
            (Command::Fit, plain && !shift && i.key_pressed(Key::F)),
            (
                Command::FocusSelection,
                plain && shift && i.key_pressed(Key::F),
            ),
            (Command::Duplicate, command && i.key_pressed(Key::D)),
            (Command::Rotate, plain && i.key_pressed(Key::T)),
            (Command::Mirror, plain && !shift && i.key_pressed(Key::M)),
            (Command::Flip, plain && shift && i.key_pressed(Key::M)),
            (Command::Lock, plain && i.key_pressed(Key::L)),
            (Command::Group, command && i.key_pressed(Key::G)),
            (Command::GrayImage, alt && !command && i.key_pressed(Key::G)),
            (Command::Front, plain && i.key_pressed(Key::CloseBracket)),
            (Command::Back, plain && i.key_pressed(Key::OpenBracket)),
            (
                Command::Arrange(arrange::How::Tidy),
                command && i.key_pressed(Key::P),
            ),
            (
                Command::ZoomIn,
                plain && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)),
            ),
            (Command::ZoomOut, plain && i.key_pressed(Key::Minus)),
            (Command::Actual, plain && i.key_pressed(Key::Num1)),
            (Command::StepImage(true), i.key_pressed(Key::PageDown)),
            (Command::StepImage(false), i.key_pressed(Key::PageUp)),
            (Command::Return, alt && i.key_pressed(Key::ArrowLeft)),
            (Command::Grid, plain && !shift && i.key_pressed(Key::G)),
            (Command::Gray, plain && shift && i.key_pressed(Key::G)),
            (Command::New, command && shift && i.key_pressed(Key::N)),
            (Command::Open, command && shift && i.key_pressed(Key::O)),
            (Command::SaveAs, command && shift && i.key_pressed(Key::S)),
            (
                Command::AddImages,
                command && !shift && i.key_pressed(Key::O),
            ),
            (Command::AddFolder, command && i.key_pressed(Key::I)),
            (Command::Export, command && i.key_pressed(Key::E)),
        ]
        .into_iter()
        .filter_map(|(c, pressed)| pressed.then_some(c))
    };
    pressed.into_iter().flat_map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers};

    #[test]
    fn quick_keys_count_in_order_and_with_what_was_held_then() {
        let key = |key, modifiers| {
            [true, false].map(|pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
        };
        let events = [
            &key(Key::V, Modifiers::NONE)[..],
            &[Event::ModifiersChanged(Modifiers::COMMAND)],
            &key(Key::A, Modifiers::COMMAND),
            &[Event::ModifiersChanged(Modifiers::NONE)],
            &key(Key::Delete, Modifiers::NONE),
        ];
        let input = egui::RawInput {
            events: events.concat(),
            ..Default::default()
        };
        let mut found = vec![];
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(input, |ui| found = commands(ui.ctx(), false));
        // Nobody draws it.
        out.textures_delta.clear();
        let wanted = [
            Command::Tool(Tool::Select),
            Command::SelectAll,
            Command::Delete,
        ];
        assert_eq!(found, wanted);
    }
}
