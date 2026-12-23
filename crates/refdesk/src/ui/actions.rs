//! What is done to the selection, from a key or from the menu.

use super::{BoardApp, lock};
use refdesk_core::{Shape, arrange};
use refdesk_engine::board::{Board, By, Layer, Op};
use refdesk_ui::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Duplicate,
    Rotate,
    Mirror,
    Front,
    Back,
    Delete,
    Arrange(arrange::How),
}

/// What the selection has to hold for an entry to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Needs {
    Any,
    Image,
    /// One picture and nothing else.
    OneImage,
    Several,
}

impl Needs {
    pub(super) fn met(self, board: &Board) -> bool {
        let chosen = board.chosen();
        let images = chosen
            .iter()
            .filter(|&&n| matches!(board.doc.items[n].shape, Shape::Image(_)))
            .count();
        match self {
            Self::Any => !chosen.is_empty(),
            Self::Image => images > 0,
            Self::OneImage => images == 1 && chosen.len() == 1,
            Self::Several => chosen.len() > 1,
        }
    }
}

impl Action {
    pub(super) fn from_command(command: Command) -> Option<Self> {
        Some(match command {
            Command::Duplicate => Self::Duplicate,
            Command::Rotate => Self::Rotate,
            Command::Mirror => Self::Mirror,
            Command::Front => Self::Front,
            Command::Back => Self::Back,
            Command::Arrange(how) => Self::Arrange(how),
            _ => return None,
        })
    }

    /// Do it to the selection as one undo step.
    pub(super) fn run(self, board: &mut Board) -> anyhow::Result<()> {
        match self {
            Self::Duplicate => board.duplicate([24. / board.doc.view.zoom; 2]).map(drop),
            // As in GTK, nothing is said when nothing is chosen.
            Self::Front | Self::Back if board.chosen().is_empty() => Ok(()),
            Self::Front => board.reorder(Layer::Front).map(drop),
            Self::Back => board.reorder(Layer::Back).map(drop),
            Self::Delete => board.delete_selected().map(drop),
            Self::Rotate | Self::Mirror => {
                let rotate = self == Self::Rotate;
                let ops: Vec<Op> = board
                    .chosen()
                    .into_iter()
                    .filter(|&n| {
                        !board.doc.items[n].locked
                            && matches!(board.doc.items[n].shape, Shape::Image(_))
                    })
                    .map(|n| {
                        let id = board.doc.items[n].id;
                        if rotate {
                            Op::Rotate { id, degrees: None }
                        } else {
                            Op::Mirror {
                                id,
                                vertical: false,
                            }
                        }
                    })
                    .collect();
                anyhow::ensure!(!ops.is_empty(), "Select an image first");
                board.edit(ops, By::PERSON).map(drop)
            }
            Self::Arrange(how) => {
                anyhow::ensure!(board.selection.len() > 1, "Select two or more items first");
                let ids = board.selection.clone();
                board
                    .edit(
                        vec![Op::Arrange {
                            ids,
                            how,
                            seed: None,
                        }],
                        By::PERSON,
                    )
                    .map(drop)
            }
        }
    }
}

impl BoardApp {
    /// Do an action and say what went wrong, if anything.
    pub(super) fn act(&mut self, action: Action) {
        let mut board = lock(&self.board);
        let done = action.run(&mut board);
        if let Err(e) = done {
            self.error = Some(format!("{e:#}"));
        }
        self.wake.after_save(&board);
    }
}
