//! The window with boards out of damaged files: it shows them, and what the
//! person does then does not end it. More seeds with `REFDESK_FUZZ`.

use super::tests::app;
use super::*;
use crate::svg::hostile_input::{EVERYTHING, Random, alone, damage_json};
use egui::{Event, Key, Modifiers, PointerButton, pos2};
use egui_kittest::Harness;
use std::fs;

fn use_it(h: &mut Harness<BoardApp>, random: &mut Random) {
    let keys = [
        (Key::A, Modifiers::COMMAND),
        (Key::Z, Modifiers::COMMAND),
        (Key::D, Modifiers::COMMAND),
        (Key::F, Modifiers::NONE),
        (Key::Num1, Modifiers::NONE),
        (Key::ArrowLeft, Modifiers::NONE),
        (Key::Delete, Modifiers::NONE),
        (Key::Escape, Modifiers::NONE),
    ];
    for _ in 0..8 {
        // On the board, not on what is around it.
        let at = pos2(
            100. + random.below(600) as f32,
            130. + random.below(300) as f32,
        );
        match random.below(3) {
            0 => {
                let &(key, modifiers) = random.pick(&keys);
                h.key_press_modifiers(modifiers, key);
            }
            1 => {
                h.hover_at(at);
                for pressed in [true, false] {
                    h.event(Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            _ => {
                h.hover_at(at);
                h.event(Event::Zoom(*random.pick(&[0.01, 0.5, 2., 100.])));
            }
        }
        h.step();
    }
}

#[test]
fn a_window_with_a_damaged_board_stays() {
    let test = alone();
    let dir = tempfile::tempdir().unwrap();
    let damage = |text: &&str, random: &mut Random| damage_json(text, random).into_bytes();
    test.survive("windows", 500, &[EVERYTHING], 40, damage, |_, text| {
        let root = dir.path().join("board");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("board.json"), text).unwrap();
        let Ok(board) = Board::open(root) else {
            return false;
        };
        let mut h = app(board, &dir.path().join("live.sock"));
        h.state_mut().pick = Box::new(|_| Box::pin(async { Vec::new() }));
        let mut random = Random::new(text.len() as u64);
        use_it(&mut h, &mut random);
        // The whole board, with all that is on it.
        lock(&h.state().board).focus(None).unwrap();
        use_it(&mut h, &mut random);
        true
    });
}
