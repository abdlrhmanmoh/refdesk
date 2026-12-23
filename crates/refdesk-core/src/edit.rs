//! A change to a board's items, described by id, so that it can be applied to
//! the items as they are by then: ids that are gone are skipped.

use crate::{Item, Pt, Rect, Shape, check_rect};
use anyhow::Result;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Move(Pt),
    Scale {
        origin: Pt,
        k: f64,
    },
    Crop(Rect),
    NoteBox {
        bounds: Rect,
        min_height: Option<f64>,
    },
    /// New words for a note, and the box laid out for them.
    Text {
        text: String,
        bounds: Rect,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// New items. They get new ids; group numbers are kept as given.
    Add(Vec<Item>),
    Change(Vec<(u64, Change)>),
    Remove(Vec<u64>),
}

impl Edit {
    /// Apply to `items`, numbering added items from `next`, and return their
    /// ids. Locked and hidden items are left alone as in `changed` and
    /// deleting. The caller checks that the result is valid.
    pub fn apply(self, items: &mut Vec<Item>, next: u64) -> Result<Vec<u64>> {
        match self {
            Edit::Add(new) => {
                let ids: Vec<u64> = (next..).take(new.len()).collect();
                items.extend(
                    new.into_iter()
                        .zip(&ids)
                        .map(|(item, &id)| Item { id, ..item }),
                );
                Ok(ids)
            }
            Edit::Change(changes) => {
                for (n, item) in changed(items, &changes)? {
                    items[n] = item;
                }
                Ok(vec![])
            }
            Edit::Remove(ids) => {
                let gone: HashSet<u64> = ids.into_iter().collect();
                items.retain(|i| i.hidden || i.locked || !gone.contains(&i.id));
                Ok(vec![])
            }
        }
    }
}

/// Positions of the items among `ids` that may be changed, back to front.
/// Locked items stay. A hidden item only goes along with a visible member of its
/// group, which keeps the group together.
pub fn movable(items: &[Item], ids: &HashSet<u64>) -> Vec<usize> {
    let mut at: Vec<usize> = (0..items.len())
        .filter(|&n| ids.contains(&items[n].id) && !items[n].locked)
        .collect();
    let seen: HashSet<u64> = at
        .iter()
        .filter(|&&n| !items[n].hidden)
        .filter_map(|&n| items[n].group)
        .collect();
    at.retain(|&n| !items[n].hidden || items[n].group.is_some_and(|g| seen.contains(&g)));
    at
}

/// The items that `changes` would replace, with their positions, as they would
/// become: what a preview shows and applying writes. All or nothing: empty when
/// any of them would leave the board's limits.
pub fn changed(items: &[Item], changes: &[(u64, Change)]) -> Result<Vec<(usize, Item)>> {
    let by_id: HashMap<u64, &Change> = changes.iter().map(|(id, c)| (*id, c)).collect();
    let ids = by_id.keys().copied().collect();
    let mut out = Vec::new();
    for n in movable(items, &ids) {
        let mut item = items[n].clone();
        let fits = match by_id[&item.id] {
            Change::Move([dx, dy]) => {
                item.move_by(*dx, *dy);
                check_rect(item.bounds).is_ok()
            }
            Change::Scale { origin, k } => {
                item.scale_about(*origin, *k);
                item.valid().is_ok()
            }
            Change::Crop(keep) => {
                if item.picture().is_none() {
                    continue;
                }
                item.crop_to(Some(*keep))?;
                true
            }
            Change::NoteBox { bounds, min_height } => {
                let Shape::Note { min_height: h, .. } = &mut item.shape else {
                    continue;
                };
                *h = *min_height;
                item.bounds = *bounds;
                true
            }
            Change::Text { text: new, bounds } => {
                let Shape::Note { text, .. } = &mut item.shape else {
                    continue;
                };
                text.clone_from(new);
                item.bounds = *bounds;
                true
            }
        };
        if !fits {
            return Ok(vec![]);
        }
        if item != items[n] {
            out.push((n, item));
        }
    }
    Ok(out)
}
