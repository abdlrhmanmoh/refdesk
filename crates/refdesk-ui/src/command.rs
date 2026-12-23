//! Keyboard shortcuts, the same in every shell. Escape and tool keys are the
//! widget's (`BoardWidget::command`); the rest belong to the shell.

use crate::tools::Tool;
use egui::Key;
use refdesk_core::arrange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Tool(Tool),
    Escape,
    SelectAll,
    Undo,
    Redo,
    Delete,
    Save,
    Fit,
    Duplicate,
    Rotate,
    Mirror,
    Front,
    Back,
    Arrange(arrange::How),
}

/// The commands pressed this frame; none while `typing` in a text field.
pub fn commands(ctx: &egui::Context, typing: bool) -> Vec<Command> {
    if typing {
        return vec![];
    }
    ctx.input(|i| {
        let (command, shift) = (i.modifiers.command, i.modifiers.shift);
        let plain = !command && !i.modifiers.alt;
        [
            (Command::Escape, i.key_pressed(Key::Escape)),
            (Command::Tool(Tool::Select), plain && i.key_pressed(Key::V)),
            (Command::Tool(Tool::Hand), plain && i.key_pressed(Key::H)),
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
            (Command::Save, command && i.key_pressed(Key::S)),
            (Command::Fit, i.key_pressed(Key::F)),
            (Command::Duplicate, command && i.key_pressed(Key::D)),
            (Command::Rotate, plain && i.key_pressed(Key::T)),
            (Command::Mirror, plain && i.key_pressed(Key::M)),
            (Command::Front, plain && i.key_pressed(Key::CloseBracket)),
            (Command::Back, plain && i.key_pressed(Key::OpenBracket)),
            (
                Command::Arrange(arrange::How::Tidy),
                command && i.key_pressed(Key::P),
            ),
        ]
        .into_iter()
        .filter_map(|(c, pressed)| pressed.then_some(c))
        .collect()
    })
}
