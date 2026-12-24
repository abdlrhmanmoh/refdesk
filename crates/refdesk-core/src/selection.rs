//! Which items are selected together. A selection is a list of ids; locked items
//! and those of kinds this version does not know are never in it.
use crate::Item;
use std::collections::HashSet;

/// The item and its group, which are chosen together, without what is locked.
pub fn family(items: &[Item], id: u64) -> Vec<u64> {
    let free = |i: &&Item| !i.locked && !i.is_unknown();
    let Some(item) = items.iter().find(|i| i.id == id).filter(free) else {
        return vec![];
    };
    match item.group {
        None => vec![id],
        Some(group) => items
            .iter()
            .filter(|i| i.group == Some(group) && !i.locked)
            .map(|i| i.id)
            .collect(),
    }
}

/// Select items and their groups, instead of or in addition to the others.
/// Locked ones are left out.
pub fn select(items: &[Item], selection: &mut Vec<u64>, ids: &[u64], add: bool) {
    if !add {
        selection.clear();
    }
    let mut seen: HashSet<u64> = selection.iter().copied().collect();
    let mut groups = HashSet::new();
    for &id in ids {
        let Some(item) = items.iter().find(|i| i.id == id && !i.is_unknown()) else {
            continue;
        };
        if item.locked {
            continue;
        }
        // A large marquee over one group must not rescan it for every member.
        let members = match item.group {
            Some(g) if !groups.insert(g) => vec![id],
            _ => family(items, id),
        };
        selection.extend(members.into_iter().filter(|&id| seen.insert(id)));
    }
}

/// Add an item and its group to the selection, or take them out.
pub fn toggle(items: &[Item], selection: &mut Vec<u64>, id: u64) {
    let family = family(items, id);
    if family.iter().all(|id| selection.contains(id)) {
        selection.retain(|id| !family.contains(id));
    } else {
        select(items, selection, &[id], true);
    }
}
