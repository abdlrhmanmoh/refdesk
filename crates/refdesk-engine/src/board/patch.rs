//! Undo stores what one change touched, not a copy of thousands of unchanged
//! items. Applying a patch turns it into its own inverse.
use refdesk_core::{
    Item,
    document::{Document, Navigation},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(super) enum Step {
    /// Other values at these positions.
    Replace(Vec<(usize, Item)>),
    Splice {
        start: usize,
        remove: usize,
        insert: Vec<Item>,
    },
    /// The same items in another order: item `i` of the result is item
    /// `from[i]` of the current span.
    Reorder { start: usize, from: Vec<u32> },
}

#[derive(Default)]
pub(super) struct Patch {
    pub(super) steps: Vec<Step>,
    pub navigation: Option<Arc<Navigation>>,
}

/// Move the wanted items out of a snapshot nobody else holds, else copy them.
fn take(items: Arc<Vec<Item>>, at: &[usize]) -> Vec<Item> {
    match Arc::try_unwrap(items) {
        Ok(items) => {
            let mut wanted = at.iter().copied().peekable();
            items
                .into_iter()
                .enumerate()
                .filter_map(|(n, item)| wanted.next_if_eq(&n).map(|_| item))
                .collect()
        }
        Err(items) => at.iter().map(|&n| items[n].clone()).collect(),
    }
}

/// For two lists holding the same ids: where each item of `before` is in `after`.
fn permutation(before: &[Item], after: &[Item]) -> Option<Vec<u32>> {
    let places: HashMap<u64, u32> = after.iter().map(|i| i.id).zip(0..).collect();
    if places.len() != after.len() {
        return None;
    }
    let mut used = vec![false; after.len()];
    before
        .iter()
        .map(|item| {
            let &n = places.get(&item.id)?;
            (!std::mem::replace(&mut used[n as usize], true)).then_some(n)
        })
        .collect()
}

impl Patch {
    /// The patch that turns `after` back into `before`.
    pub fn between(before: Arc<Vec<Item>>, after: &[Item]) -> Self {
        let mut steps = Vec::new();
        if before.len() == after.len() {
            let differs = |(a, b): (&Item, &Item)| a.id != b.id;
            let first = before.iter().zip(after).position(differs);
            let span = first.map(|s| {
                let e = before.iter().zip(after).rposition(differs).unwrap_or(s);
                (s, e + 1)
            });
            let order = match span {
                Some((s, e)) => permutation(&before[s..e], &after[s..e]).map(|from| (s, from)),
                None => None,
            };
            if span.is_none() || order.is_some() {
                // Where each old position is now.
                let now = |n: usize| match &order {
                    Some((s, from)) if (*s..s + from.len()).contains(&n) => {
                        s + from[n - s] as usize
                    }
                    _ => n,
                };
                let changed: Vec<usize> = (0..before.len())
                    .filter(|&n| before[n] != after[now(n)])
                    .collect();
                if let Some((start, from)) = order {
                    steps.push(Step::Reorder { start, from });
                }
                if !changed.is_empty() {
                    let old = take(before, &changed);
                    steps.push(Step::Replace(changed.into_iter().zip(old).collect()));
                }
                return Self {
                    steps,
                    navigation: None,
                };
            }
        }
        let start = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        let tail = before[start..]
            .iter()
            .rev()
            .zip(after[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let at: Vec<usize> = (start..before.len() - tail).collect();
        let remove = after.len() - start - tail;
        if !at.is_empty() || remove != 0 {
            steps.push(Step::Splice {
                start,
                remove,
                insert: take(before, &at),
            });
        }
        Self {
            steps,
            navigation: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.navigation.is_none()
    }

    pub fn apply(mut self, doc: &mut Document) -> Self {
        if let Some(previous) = &mut self.navigation {
            std::mem::swap(previous, &mut doc.navigation);
        }
        // Never break sharing of the item snapshot for a metadata-only edit.
        if self.steps.is_empty() {
            return self;
        }
        let items = doc.items_mut();
        for step in &mut self.steps {
            match step {
                Step::Replace(values) => {
                    for (n, item) in values {
                        std::mem::swap(&mut items[*n], item);
                    }
                }
                Step::Splice {
                    start,
                    remove,
                    insert,
                } => {
                    let new = std::mem::take(insert);
                    let count = new.len();
                    *insert = items.splice(*start..*start + *remove, new).collect();
                    *remove = count;
                }
                Step::Reorder { start, from } => {
                    let mut slots: Vec<Option<Item>> =
                        items.drain(*start..*start + from.len()).map(Some).collect();
                    let moved: Vec<Item> = from
                        .iter()
                        .map(|&n| slots[n as usize].take().expect("a permutation"))
                        .collect();
                    items.splice(*start..*start, moved);
                    let mut back = vec![0; from.len()];
                    for (i, &n) in from.iter().enumerate() {
                        back[n as usize] = i as u32;
                    }
                    *from = back;
                }
            }
        }
        self.steps.reverse();
        self
    }

    /// Items of `after` this change made or altered.
    pub fn touched<'a>(&'a self, after: &'a [Item]) -> impl Iterator<Item = &'a Item> {
        // Replaced positions are those from before the items changed places.
        let order = self.steps.iter().find_map(|step| match step {
            Step::Reorder { start, from } => Some((*start, from)),
            _ => None,
        });
        let now = move |n: usize| match order {
            Some((s, from)) if (s..s + from.len()).contains(&n) => s + from[n - s] as usize,
            _ => n,
        };
        self.steps.iter().flat_map(move |step| {
            let (replaced, span): (&[(usize, Item)], &[Item]) = match step {
                Step::Replace(values) => (values, &[]),
                Step::Splice { start, remove, .. } => (&[], &after[*start..start + remove]),
                Step::Reorder { .. } => (&[], &[]),
            };
            replaced.iter().map(move |v| &after[now(v.0)]).chain(span)
        })
    }

    pub fn adds_or_removes(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Splice { .. }))
    }

    /// Ids that were on the board before and are not in `after`.
    pub fn removed(&self, after: &[Item]) -> HashSet<u64> {
        let mut gone = HashSet::new();
        for step in &self.steps {
            if let Step::Splice {
                start,
                remove,
                insert,
            } = step
            {
                gone.extend(insert.iter().map(|i| i.id));
                for item in &after[*start..start + remove] {
                    gone.remove(&item.id);
                }
            }
        }
        gone
    }

    /// Items only this patch still holds.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.steps.iter().flat_map(|step| {
            let (replaced, inserted): (&[(usize, Item)], &[Item]) = match step {
                Step::Replace(values) => (values, &[]),
                Step::Splice { insert, .. } => (&[], insert),
                Step::Reorder { .. } => (&[], &[]),
            };
            replaced.iter().map(|v| &v.1).chain(inserted)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::Shape;

    fn item(id: u64) -> Item {
        Item::new(id, Shape::Rect, [id as f64, 0., 1., 1.], "#ff855e", 1.)
    }

    /// Any change, applied backwards and forwards again, gives both lists back.
    #[test]
    fn every_kind_of_change_reverses() {
        let before: Vec<Item> = (1..=8).map(item).collect();
        let moved = |mut i: Item| {
            i.bounds[1] = 5.;
            i
        };
        let changes: [&dyn Fn(&mut Vec<Item>); 8] = [
            &|v| v[3] = moved(v[3].clone()),
            &|v| v.push(item(20)),
            &|v| {
                v.remove(2);
                v.remove(4);
            },
            &|v| {
                let a = v.remove(1);
                v.push(a);
            },
            &|v| {
                v.swap(2, 5);
                v[5] = moved(v[5].clone());
                v[0] = moved(v[0].clone());
            },
            &|v| v.reverse(),
            &|v| v[4] = item(30),
            &|v| {
                v.clear();
                v.push(item(40));
            },
        ];
        for (n, change) in changes.iter().enumerate() {
            let mut after = before.clone();
            change(&mut after);
            let mut doc = Document::empty();
            doc.items = Arc::new(after.clone());
            let undo = Patch::between(Arc::new(before.clone()), &doc.items);
            let redo = undo.apply(&mut doc);
            assert_eq!(*doc.items, before, "undo {n}");
            let undo = redo.apply(&mut doc);
            assert_eq!(*doc.items, after, "redo {n}");
            undo.apply(&mut doc);
            assert_eq!(*doc.items, before, "undo again {n}");
        }
        assert!(Patch::between(Arc::new(before.clone()), &before).is_empty());
    }
}
