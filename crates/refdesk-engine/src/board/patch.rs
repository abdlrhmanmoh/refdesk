//! Undo keeps what one change touched, not a copy of the board, and can take it
//! back after others have changed the board: what is still as the change left
//! it is restored, item by item, and the rest stays.
use refdesk_core::{
    Item,
    document::{Document, Navigation, StoredView},
};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::Arc,
};

/// Items remembered below one that goes or moves, to put it back among them.
const NEAR: usize = 8;

/// Why an item was not taken back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Changed since.
    Changed,
    /// Deleted since.
    Deleted,
    /// Moved in the stacking order since.
    Restacked,
    /// Locked, which only an AI's own undo respects.
    Locked,
}

impl Why {
    pub fn word(self) -> &'static str {
        match self {
            Self::Changed => "changed since",
            Self::Deleted => "deleted since",
            Self::Restacked => "restacked since",
            Self::Locked => "locked",
        }
    }
}

/// What an undo or redo left as it was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Left {
    pub items: Vec<(u64, Why)>,
    /// Saved views and groups that were saved or removed again since.
    pub names: Vec<String>,
}

impl Left {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.names.is_empty()
    }
}

impl fmt::Display for Left {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        const SHOWN: usize = 10;
        let items = self.items.iter().map(|(id, why)| {
            let why = why.word();
            format!("item {id} ({why})")
        });
        let names = self.names.iter().map(|n| format!("\"{n}\" (saved again)"));
        let mut all: Vec<String> = items.chain(names).collect();
        if all.len() > SHOWN {
            let more = all.len() - SHOWN;
            all.truncate(SHOWN);
            all.push(format!("{more} more"));
        }
        write!(out, "{}", all.join(", "))
    }
}

/// A saved view or group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Name {
    View(String),
    Group(String),
}

#[derive(Clone)]
pub(super) enum Saved {
    View(StoredView),
    Group(Vec<u64>),
}

fn saved(nav: &Navigation, name: &Name) -> Option<Saved> {
    match name {
        Name::View(n) => nav.views.get(n).cloned().map(Saved::View),
        Name::Group(n) => nav.groups.get(n).cloned().map(Saved::Group),
    }
}

/// When each item was last restacked, and each name last saved or removed, by
/// a change that is still in effect.
#[derive(Default)]
pub(super) struct Stamps {
    items: HashMap<u64, u64>,
    names: HashMap<Name, u64>,
}

impl Stamps {
    fn item(&self, id: u64) -> u64 {
        self.items.get(&id).copied().unwrap_or(0)
    }
    fn name(&self, name: &Name) -> u64 {
        self.names.get(name).copied().unwrap_or(0)
    }
}

/// New stamps, to keep only once the change is saved.
#[derive(Default)]
pub(super) struct Marks {
    items: Vec<(u64, u64)>,
    names: Vec<(Name, u64)>,
}

impl Marks {
    pub fn keep(self, stamps: &mut Stamps) {
        stamps.items.extend(self.items);
        stamps.names.extend(self.names);
    }
}

#[derive(Clone)]
struct Spot {
    at: usize,
    /// Ids just below, nearest first.
    under: Vec<u64>,
}

impl Spot {
    fn of(items: &[Item], at: usize) -> Self {
        let below = items[..at].iter().rev().take(NEAR);
        Self {
            at,
            under: below.map(|i| i.id).collect(),
        }
    }
}

/// One item as it was and as the change left it.
#[derive(Clone)]
struct Edit {
    id: u64,
    was: Option<Item>,
    now: Option<Item>,
    /// Where it was, when the change removed or restacked it.
    spot: Option<Spot>,
    /// Its stacking stamp before and after, when the change restacked it.
    restack: Option<(u64, u64)>,
}

#[derive(Clone)]
struct Named {
    name: Name,
    was: Option<Saved>,
    stamp: (u64, u64),
}

/// Members a saved group lost because their items went.
#[derive(Clone)]
struct Pruned {
    name: String,
    members: Vec<(usize, u64)>,
    stamp: u64,
}

#[derive(Clone, Default)]
pub(super) struct Step {
    /// Later changes have higher numbers.
    pub seq: u64,
    /// The number it had at first, which it keeps when it is undone and redone.
    pub id: u64,
    edits: Vec<Edit>,
    named: Vec<Named>,
    pruned: Vec<Pruned>,
    /// For the person's "Undo AI": whose step it took back, and that step.
    pub theirs: Option<(String, Box<Step>)>,
}

/// The items present in both lists that did not certainly keep their place
/// among the others. A swap of two neighbours counts both.
fn restacked(before: &[Item], after: &[Item]) -> HashSet<u64> {
    let places: HashMap<u64, usize> = before.iter().map(|i| i.id).zip(0..).collect();
    let common: Vec<(u64, usize)> = after
        .iter()
        .filter_map(|i| places.get(&i.id).map(|&n| (i.id, n)))
        .collect();
    if common.is_sorted_by_key(|c| c.1) {
        return HashSet::new();
    }
    // The longest rising run ending at each value.
    fn runs(values: impl Iterator<Item = isize>) -> Vec<usize> {
        let mut tails: Vec<isize> = Vec::new();
        values
            .map(|v| {
                let n = tails.partition_point(|&t| t < v);
                match tails.get_mut(n) {
                    Some(tail) => *tail = v,
                    None => tails.push(v),
                }
                n + 1
            })
            .collect()
    }
    let ending = runs(common.iter().map(|c| c.1 as isize));
    let mut starting = runs(common.iter().rev().map(|c| -(c.1 as isize)));
    starting.reverse();
    let longest = ending.iter().copied().max().unwrap_or(0);
    let on_longest = |n: usize| ending[n] + starting[n] == longest + 1;
    let mut rivals = vec![0; longest + 1];
    for n in (0..common.len()).filter(|&n| on_longest(n)) {
        rivals[ending[n]] += 1;
    }
    (0..common.len())
        .filter(|&n| !on_longest(n) || rivals[ending[n]] > 1)
        .map(|n| common[n].0)
        .collect()
}

/// Take items that went out of saved groups.
fn prune(nav: &mut Arc<Navigation>, gone: &HashSet<u64>, stamps: &Stamps) -> Vec<Pruned> {
    if !nav.groups.values().flatten().any(|id| gone.contains(id)) {
        return Vec::new();
    }
    let mut pruned = Vec::new();
    Arc::make_mut(nav).groups.retain(|name, ids| {
        let members: Vec<(usize, u64)> = ids
            .iter()
            .copied()
            .enumerate()
            .filter(|m| gone.contains(&m.1))
            .collect();
        if !members.is_empty() {
            ids.retain(|id| !gone.contains(id));
            pruned.push(Pruned {
                name: name.clone(),
                members,
                stamp: stamps.name(&Name::Group(name.clone())),
            });
        }
        !ids.is_empty()
    });
    pruned
}

impl Step {
    /// The change that turned `before` into the items of `doc`. Takes deleted
    /// items out of saved groups as part of it.
    pub fn between(
        seq: u64,
        before: &[Item],
        doc: &mut Document,
        stamps: &Stamps,
    ) -> (Self, Marks) {
        let after = &doc.items;
        let moved = restacked(before, after);
        let mut here: HashMap<u64, &Item> = after.iter().map(|i| (i.id, i)).collect();
        let mut marks = Marks::default();
        let mut edits = Vec::new();
        let mut gone = HashSet::new();
        for (at, was) in before.iter().enumerate() {
            let now = here.remove(&was.id);
            let restack = (now.is_some() && moved.contains(&was.id)).then(|| {
                marks.items.push((was.id, seq));
                (stamps.item(was.id), seq)
            });
            if now == Some(was) && restack.is_none() {
                continue;
            }
            if now.is_none() {
                gone.insert(was.id);
            }
            edits.push(Edit {
                id: was.id,
                was: Some(was.clone()),
                now: now.cloned(),
                spot: (now.is_none() || restack.is_some()).then(|| Spot::of(before, at)),
                restack,
            });
        }
        for item in after.iter().filter(|i| here.contains_key(&i.id)) {
            edits.push(Edit {
                id: item.id,
                was: None,
                now: Some(item.clone()),
                spot: None,
                restack: None,
            });
        }
        let step = Self {
            seq,
            id: seq,
            edits,
            pruned: prune(&mut doc.navigation, &gone, stamps),
            ..Self::default()
        };
        (step, marks)
    }

    /// The change of one saved view or group from what it was in `before`.
    pub fn named(seq: u64, before: &Navigation, name: Name, stamps: &Stamps) -> (Self, Marks) {
        let marks = Marks {
            items: Vec::new(),
            names: vec![(name.clone(), seq)],
        };
        let step = Self {
            seq,
            id: seq,
            named: vec![Named {
                was: saved(before, &name),
                stamp: (stamps.name(&name), seq),
                name,
            }],
            ..Self::default()
        };
        (step, marks)
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.named.is_empty()
    }

    /// Items this change made or altered, as it left them.
    pub fn touched(&self) -> impl Iterator<Item = &Item> {
        self.edits.iter().filter_map(|e| e.now.as_ref())
    }

    pub fn adds_or_removes(&self) -> bool {
        self.edits
            .iter()
            .any(|e| e.was.is_none() || e.now.is_none())
    }

    /// Items that taking this back may put on the board again.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        let own = self.edits.iter().filter_map(|e| e.was.as_ref());
        let theirs = self.theirs.iter().flat_map(|(_, step)| {
            let was = step.edits.iter().filter_map(|e| e.was.as_ref());
            was.collect::<Vec<_>>()
        });
        own.chain(theirs)
    }

    /// Take this change back where the board still is as it left it. Returns
    /// the change this made, to take back in turn, and what was left alone.
    /// What is already as it was counts as neither.
    pub fn take_back(
        &self,
        seq: u64,
        doc: &mut Document,
        stamps: &Stamps,
        respect_locks: bool,
    ) -> (Self, Marks, Left) {
        let mut done = Self {
            seq,
            id: seq,
            ..Self::default()
        };
        let mut marks = Marks::default();
        let mut left = Left::default();
        let items = doc.items.clone();
        let at: HashMap<u64, usize> = items.iter().map(|i| i.id).zip(0..).collect();
        let mut replace: HashMap<u64, &Item> = HashMap::new();
        let mut take_out = HashSet::new();
        let mut put: Vec<(&Spot, Item)> = Vec::new();
        let mut added: Vec<Item> = Vec::new();
        let mut gone = HashSet::new();
        for e in &self.edits {
            let n = at.get(&e.id).copied();
            let cur = n.map(|n| &items[n]);
            let content = e.was != e.now;
            let reverted = content && cur == e.was.as_ref();
            if reverted && e.restack.is_none_or(|r| stamps.item(e.id) == r.0) {
                continue;
            }
            let why = match (cur, &e.now) {
                (None, Some(_)) if e.was.is_none() => continue,
                (None, Some(_)) => Some(Why::Deleted),
                (Some(_), _) if content && !reverted && cur != e.now.as_ref() => Some(Why::Changed),
                (Some(_), _) if e.restack.is_some_and(|r| stamps.item(e.id) != r.1) => {
                    Some(Why::Restacked)
                }
                // Deleting it would throw away that someone restacked it.
                (Some(_), Some(_)) if e.was.is_none() && stamps.item(e.id) > self.seq => {
                    Some(Why::Restacked)
                }
                (Some(c), Some(now))
                    if respect_locks
                        && c.locked
                        && !(now.locked && e.was.as_ref().is_some_and(|w| !w.locked)) =>
                {
                    Some(Why::Locked)
                }
                _ => None,
            };
            if let Some(why) = why {
                left.items.push((e.id, why));
                continue;
            }
            // A change of stacking alone keeps what the item holds now.
            let new = if content { e.was.as_ref() } else { cur };
            match new {
                None => {
                    take_out.insert(e.id);
                    gone.insert(e.id);
                }
                Some(item) => match (&e.spot, cur) {
                    (Some(spot), _) => {
                        take_out.insert(e.id);
                        put.push((spot, item.clone()));
                    }
                    (None, None) => added.push(item.clone()),
                    (None, Some(_)) => {
                        replace.insert(e.id, item);
                    }
                },
            }
            let restack = e.restack.map(|(prior, mine)| {
                marks.items.push((e.id, prior));
                (mine, prior)
            });
            let moves = new.is_none() || restack.is_some();
            done.edits.push(Edit {
                id: e.id,
                was: cur.cloned(),
                now: new.cloned(),
                spot: n.filter(|_| moves).map(|n| Spot::of(&items, n)),
                restack,
            });
        }
        if !done.edits.is_empty() {
            let list = doc.items_mut();
            for item in list.iter_mut() {
                if let Some(new) = replace.get(&item.id) {
                    *item = (*new).clone();
                }
            }
            if !take_out.is_empty() || !put.is_empty() {
                let kept: Vec<Item> = list
                    .drain(..)
                    .filter(|i| !take_out.contains(&i.id))
                    .collect();
                *list = place(kept, put, |id| stamps.item(id) > self.seq);
            }
            list.append(&mut added);
        }
        done.pruned = prune(&mut doc.navigation, &gone, stamps);
        self.restore_names(doc, stamps, &mut done, &mut marks, &mut left);
        (done, marks, left)
    }

    fn restore_names(
        &self,
        doc: &mut Document,
        stamps: &Stamps,
        done: &mut Self,
        marks: &mut Marks,
        left: &mut Left,
    ) {
        if self.named.is_empty() && self.pruned.is_empty() {
            return;
        }
        let here: HashSet<u64> = doc.items.iter().map(|i| i.id).collect();
        for named in &self.named {
            let (prior, mine) = named.stamp;
            if stamps.name(&named.name) != mine {
                let (Name::View(name) | Name::Group(name)) = &named.name;
                left.names.push(name.clone());
                continue;
            }
            done.named.push(Named {
                name: named.name.clone(),
                was: saved(&doc.navigation, &named.name),
                stamp: (mine, prior),
            });
            marks.names.push((named.name.clone(), prior));
            let nav = Arc::make_mut(&mut doc.navigation);
            match (&named.name, &named.was) {
                (Name::View(n), Some(Saved::View(view))) => {
                    nav.views.insert(n.clone(), view.clone());
                }
                (Name::View(n), _) => {
                    nav.views.remove(n);
                }
                (Name::Group(n), was) => {
                    let mut ids = match was {
                        Some(Saved::Group(ids)) => ids.clone(),
                        _ => Vec::new(),
                    };
                    ids.retain(|id| here.contains(id));
                    if ids.is_empty() {
                        nav.groups.remove(n);
                    } else {
                        nav.groups.insert(n.clone(), ids);
                    }
                }
            }
        }
        for pruned in &self.pruned {
            if stamps.name(&Name::Group(pruned.name.clone())) != pruned.stamp
                || !pruned.members.iter().any(|m| here.contains(&m.1))
            {
                continue;
            }
            let groups = &mut Arc::make_mut(&mut doc.navigation).groups;
            let ids = groups.entry(pruned.name.clone()).or_default();
            for &(at, id) in &pruned.members {
                if here.contains(&id) && !ids.contains(&id) {
                    ids.insert(at.min(ids.len()), id);
                }
            }
        }
    }
}

/// Put each item back just above the nearest of those it was above, unless
/// someone else moved that one since.
fn place(
    kept: Vec<Item>,
    mut put: Vec<(&Spot, Item)>,
    moved_since: impl Fn(u64) -> bool,
) -> Vec<Item> {
    put.sort_by_key(|p| p.0.at);
    let mut present: HashSet<u64> = kept.iter().map(|i| i.id).collect();
    // What goes right above each item; None is the bottom.
    let mut above: HashMap<Option<u64>, Vec<Item>> = HashMap::new();
    for (spot, item) in put {
        let mut under = spot
            .under
            .iter()
            .copied()
            .find(|&id| present.contains(&id) && !moved_since(id));
        // Everything it was above is gone: go by its number.
        if under.is_none() && spot.under.len() == NEAR {
            under = kept
                .get(spot.at.min(kept.len()).wrapping_sub(1))
                .map(|i| i.id);
        }
        present.insert(item.id);
        above.entry(under).or_default().push(item);
    }
    let mut out = Vec::with_capacity(present.len());
    let mut stack = Vec::new();
    let bottom = above.remove(&None).unwrap_or_default();
    for item in bottom.into_iter().chain(kept) {
        stack.push(item);
        while let Some(item) = stack.pop() {
            if let Some(next) = above.remove(&Some(item.id)) {
                stack.extend(next.into_iter().rev());
            }
            out.push(item);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::Shape;

    fn item(id: u64) -> Item {
        Item::new(id, Shape::Rect, [id as f64, 0., 1., 1.], "#ff855e", 1.)
    }

    /// Any change, taken back and done again, gives both lists back.
    #[test]
    fn every_kind_of_change_reverses() {
        let before: Vec<Item> = (1..=40).map(item).collect();
        let moved = |mut i: Item| {
            i.bounds[1] = 5.;
            i
        };
        let changes: [&dyn Fn(&mut Vec<Item>); 10] = [
            &|v| v[3] = moved(v[3].clone()),
            &|v| v.push(item(90)),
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
            &|v| v[4] = item(91),
            &|v| {
                v.clear();
                v.push(item(92));
            },
            &|v| {
                v.drain(5..30);
                v.reverse();
            },
            &|v| v.rotate_left(17),
        ];
        let mut stamps = Stamps::default();
        for (n, change) in changes.iter().enumerate() {
            let mut after = before.clone();
            change(&mut after);
            let mut doc = Document::empty();
            doc.items = Arc::new(after.clone());
            let seq = n as u64 * 10 + 1;
            let (mut step, marks) = Step::between(seq, &before, &mut doc, &stamps);
            marks.keep(&mut stamps);
            for (turn, wanted) in [&before, &after, &before].into_iter().enumerate() {
                let (done, marks, left) =
                    step.take_back(seq + turn as u64 + 1, &mut doc, &stamps, false);
                marks.keep(&mut stamps);
                assert!(left.is_empty(), "change {n}, turn {turn}: {left}");
                assert_eq!(*doc.items, *wanted, "change {n}, turn {turn}");
                step = done;
            }
        }
    }

    #[test]
    fn a_swap_of_neighbours_restacks_both() {
        let list = |ids: &[u64]| ids.iter().map(|&id| item(id)).collect::<Vec<_>>();
        let ids = |v: &[u64]| v.iter().copied().collect::<HashSet<u64>>();
        let before = list(&[1, 2, 3, 4]);
        assert_eq!(restacked(&before, &list(&[1, 3, 2, 4])), ids(&[2, 3]));
        assert_eq!(restacked(&before, &list(&[2, 3, 4, 1])), ids(&[1]));
        assert_eq!(restacked(&before, &list(&[1, 3, 4])), ids(&[]));
    }
}
