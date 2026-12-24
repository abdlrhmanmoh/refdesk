//! What is done to the selection, from a key or from the menu.

use super::{BoardApp, lock};
use refdesk_core::{Item, Shape, arrange};
use refdesk_engine::board::{Board, By, Layer, Op};
use refdesk_ui::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Duplicate,
    Rotate,
    Mirror,
    /// Upside down.
    Flip,
    Front,
    Back,
    Delete,
    Arrange(arrange::How),
    /// Lock the selection, which lets go of it.
    Lock,
    /// Unlock this item with its group, and select it.
    Unlock(u64),
    /// Group the selection, or take it apart if it is one group.
    Group,
    /// How much of it shows, in percent.
    Opacity(u8),
    /// Grayscale on, or off if all selected images have it.
    GrayImage,
    Color(&'static str),
}

/// What of the selection decides which entries the menu has.
pub(super) struct Chosen {
    pub(super) count: usize,
    pub(super) images: usize,
    /// Images, videos and models: only these are made the same size.
    pub(super) media: usize,
    /// All of its images are in grayscale.
    pub(super) gray: bool,
    /// The opacity of all of it in percent, if that is one.
    pub(super) opacity: Option<u8>,
    /// Some of it is drawn or written in a color.
    pub(super) inked: bool,
    /// That color, if it is one.
    pub(super) color: Option<String>,
    /// It is one group.
    pub(super) group: bool,
}

impl Chosen {
    pub(super) fn of(board: &Board) -> Self {
        let at = board.chosen();
        let items = || at.iter().map(|&n| &board.doc.items[n]);
        let images = || items().filter(|i| is_image(i));
        Self {
            count: at.len(),
            images: images().count(),
            media: items().filter(|i| i.is_media()).count(),
            gray: images().all(|i| i.gray),
            opacity: common(items().map(|i| (i.opacity * 100.).round() as u8)),
            inked: items().any(is_inked),
            color: common(items().filter(|i| is_inked(i)).map(|i| &i.color)).cloned(),
            group: board.chosen_group().is_some(),
        }
    }
}

fn is_image(item: &Item) -> bool {
    matches!(item.shape, Shape::Image(_))
}

/// Notes and what is drawn: the rest has colors of its own.
fn is_inked(item: &Item) -> bool {
    !item.is_media()
}

/// What all of them are, if they are all the same.
fn common<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|other| other == first).then_some(first)
}

fn chosen_ids(board: &Board) -> Vec<u64> {
    let at = board.chosen().into_iter();
    at.map(|n| board.doc.items[n].id).collect()
}

/// Change those of the selected items that `which` picks, as one undo step.
fn set(
    board: &mut Board,
    which: fn(&Item) -> bool,
    change: impl Fn(&mut Item),
) -> anyhow::Result<()> {
    let at = board.chosen();
    let done = board.change(|items| {
        for n in at {
            if which(&items[n]) {
                change(&mut items[n]);
            }
        }
        Ok(())
    });
    done.map(drop)
}

impl Action {
    pub(super) fn from_command(command: Command) -> Option<Self> {
        Some(match command {
            Command::Duplicate => Self::Duplicate,
            Command::Rotate => Self::Rotate,
            Command::Mirror => Self::Mirror,
            Command::Flip => Self::Flip,
            Command::Lock => Self::Lock,
            Command::Group => Self::Group,
            Command::GrayImage => Self::GrayImage,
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
            Self::Rotate | Self::Mirror | Self::Flip => {
                let ops: Vec<Op> = board
                    .chosen()
                    .into_iter()
                    .filter(|&n| is_image(&board.doc.items[n]))
                    .map(|n| {
                        let id = board.doc.items[n].id;
                        if self == Self::Rotate {
                            Op::Rotate { id, degrees: None }
                        } else {
                            Op::Mirror {
                                id,
                                vertical: self == Self::Flip,
                            }
                        }
                    })
                    .collect();
                anyhow::ensure!(!ops.is_empty(), "Select an image first");
                board.edit(ops, By::PERSON).map(drop)
            }
            Self::Arrange(how) => {
                let mut ids = chosen_ids(board);
                if how == arrange::How::Tidy && ids.is_empty() {
                    let items = board.doc.items.iter();
                    let open = items.filter(|i| !i.hidden && !i.locked);
                    ids = open.map(|i| i.id).collect();
                    if ids.len() < 2 {
                        return Ok(());
                    }
                }
                anyhow::ensure!(ids.len() > 1, "Select two or more items first");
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
            Self::Lock => set(board, |_| true, |i| i.locked = true),
            Self::Unlock(id) => {
                let group = board.get(id).and_then(|i| i.group);
                board.change(|items| {
                    for item in items {
                        if item.id == id || group.is_some() && item.group == group {
                            item.locked = false;
                        }
                    }
                    Ok(())
                })?;
                board.select(&[id], false);
                Ok(())
            }
            Self::Group => {
                let op = match board.chosen_group() {
                    Some(ids) => Op::Ungroup { ids },
                    None => {
                        let ids = chosen_ids(board);
                        anyhow::ensure!(ids.len() > 1, "Select two or more items first");
                        Op::Group { ids }
                    }
                };
                board.edit(vec![op], By::PERSON).map(drop)
            }
            Self::Opacity(percent) => {
                let opacity = f64::from(percent) / 100.;
                set(board, |_| true, |i| i.opacity = opacity)
            }
            Self::GrayImage => {
                let chosen = Chosen::of(board);
                anyhow::ensure!(chosen.images > 0, "Select an image first");
                set(board, is_image, |i| i.gray = !chosen.gray)
            }
            Self::Color(ink) => set(board, is_inked, |i| i.color = ink.into()),
        }
    }
}

impl BoardApp {
    /// Do an action, or say for a moment why it cannot be done.
    pub(super) fn act(&mut self, action: Action) {
        let mut board = lock(&self.board);
        let any = !board.chosen().is_empty();
        match action.run(&mut board) {
            Err(e) => self.toast.show(format!("{e:#}")),
            // It no longer reacts to a click, and nothing shows why.
            Ok(()) if action == Action::Lock && any => {
                self.toast.show("Locked. Right-click to unlock.");
            }
            Ok(()) => {}
        }
        self.wake.after_save(&board);
    }
}
