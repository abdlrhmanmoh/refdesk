//! The selection and what is done to it as a whole: duplicate, stacking order,
//! copy and paste, and taking back one earlier change.
use super::Board;
use anyhow::{Context, Result, ensure};
use refdesk_core::{AssetKind, Assets, Item, Pt, bounds, check_rect, inside};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Where to move the selection in the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Front,
    Back,
    /// One step towards the front.
    Forward,
    /// One step towards the back.
    Backward,
}

mod base64_bytes {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(data: &[u8], out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&STANDARD.encode(data))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(input)?)
            .map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipFile {
    pub key: String,
    #[serde(with = "base64_bytes")]
    pub data: Vec<u8>,
}

/// Items with their files, to paste into this or another board.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub items: Vec<Item>,
    pub files: Vec<ClipFile>,
}

impl Clip {
    /// Reads the files, so call it from a worker when they may be large.
    pub fn gather(items: Vec<Item>, assets: &dyn Assets) -> Result<Self> {
        let mut files = BTreeMap::new();
        for item in &items {
            let main = item.asset().map(|a| a.1);
            for (kind, key) in item.assets() {
                if files.contains_key(key) {
                    continue;
                }
                match assets.bytes(kind, key) {
                    Ok(data) => files.insert(key.to_owned(), data),
                    Err(e) if main == Some(key) => return Err(e),
                    // The original behind a cut-out is optional.
                    Err(_) => continue,
                };
            }
        }
        Ok(Self {
            items,
            files: files
                .into_iter()
                .map(|(key, data)| ClipFile { key, data })
                .collect(),
        })
    }
}

/// What one edit did, kept so that it can be taken back after later changes.
#[derive(Clone)]
pub struct Change {
    /// Changed and deleted items as they were, with their places.
    was: Vec<(usize, Item)>,
    /// Changed and added items as the edit left them.
    now: HashMap<u64, Item>,
}

impl Change {
    /// Compare the items before and after an edit. None when nothing differs.
    pub fn between(before: &[Item], after: &[Item]) -> Option<Self> {
        let mut now: HashMap<u64, &Item> = after.iter().map(|i| (i.id, i)).collect();
        let mut was = Vec::new();
        let mut changed = HashMap::new();
        for (n, item) in before.iter().enumerate() {
            match now.remove(&item.id) {
                Some(after) if after == item => {}
                after => {
                    was.push((n, item.clone()));
                    changed.extend(after.map(|a| (a.id, a.clone())));
                }
            }
        }
        changed.extend(now.into_values().map(|a| (a.id, a.clone())));
        (!was.is_empty() || !changed.is_empty()).then_some(Self { was, now: changed })
    }
}

impl Board {
    /// The selected item, only when there is exactly one.
    pub fn selected(&self) -> Option<u64> {
        match self.selection[..] {
            [id] => Some(id),
            _ => None,
        }
    }
    /// Positions of the selected items, back to front.
    pub fn chosen(&self) -> Vec<usize> {
        let ids: HashSet<u64> = self.selection.iter().copied().collect();
        if ids.is_empty() {
            return vec![];
        }
        (0..self.doc.items.len())
            .filter(|&n| ids.contains(&self.doc.items[n].id))
            .collect()
    }
    pub(super) fn prune_selection(&mut self) {
        if !self.selection.is_empty() {
            self.selection = self
                .chosen()
                .into_iter()
                .map(|n| self.doc.items[n].id)
                .collect();
        }
    }

    /// The item and the unlocked members of its group, which are chosen together.
    pub fn family(&self, id: u64) -> Vec<u64> {
        let Some(item) = self.get(id) else {
            return vec![];
        };
        match item.group {
            None => vec![id],
            Some(group) => self
                .doc
                .items
                .iter()
                .filter(|i| i.id == id || (i.group == Some(group) && !i.locked))
                .map(|i| i.id)
                .collect(),
        }
    }
    /// Select items and their groups, instead of or in addition to the others.
    pub fn select(&mut self, ids: &[u64], add: bool) {
        if !add {
            self.selection.clear();
        }
        let mut seen: HashSet<u64> = self.selection.iter().copied().collect();
        let mut groups = HashSet::new();
        for &id in ids {
            // A large marquee over one group must not rescan it for every member.
            let group = self.get(id).and_then(|i| i.group);
            let members = match group {
                Some(g) if !groups.insert(g) => vec![id],
                _ => self.family(id),
            };
            self.selection
                .extend(members.into_iter().filter(|&id| seen.insert(id)));
        }
    }
    /// Add an item and its group to the selection, or take them out.
    pub fn toggle(&mut self, id: u64) {
        let family = self.family(id);
        if family.iter().all(|id| self.selection.contains(id)) {
            self.selection.retain(|id| !family.contains(id));
        } else {
            self.select(&[id], true);
        }
    }
    /// Everything that is visible and not locked.
    pub fn select_all(&mut self) {
        self.selection = self
            .doc
            .items
            .iter()
            .filter(|i| !i.hidden && !i.locked)
            .map(|i| i.id)
            .collect();
    }

    /// Move the selection, as a step of a drag: this starts a change if none is
    /// in progress, so end it with `commit` or `cancel`. Locked items stay. A
    /// hidden item only goes along with a visible member of its group, which
    /// keeps the group together. Nothing moves if any item would leave the
    /// board's limits. True when something moved.
    pub fn move_selected(&mut self, dx: f64, dy: f64) -> bool {
        if dx == 0. && dy == 0. {
            return false;
        }
        let mut at = self.chosen();
        let items = &self.doc.items;
        at.retain(|&n| !items[n].locked);
        let seen: HashSet<u64> = at
            .iter()
            .filter(|&&n| !items[n].hidden)
            .filter_map(|&n| items[n].group)
            .collect();
        at.retain(|&n| !items[n].hidden || items[n].group.is_some_and(|g| seen.contains(&g)));
        let fits = |&n: &usize| {
            let [x, y, w, h] = items[n].bounds;
            check_rect([x + dx, y + dy, w, h]).is_ok()
        };
        if at.is_empty() || !at.iter().all(fits) {
            return false;
        }
        self.begin();
        let items = self.doc.items_mut();
        for n in at {
            items[n].move_by(dx, dy);
        }
        true
    }

    /// Delete the selection as one undo step and return how many items went.
    /// Hidden items cannot be seen to be selected and locked ones are
    /// protected, so both stay.
    pub fn delete_selected(&mut self) -> Result<usize> {
        self.idle_only()?;
        let gone: HashSet<u64> = self
            .chosen()
            .into_iter()
            .map(|n| &self.doc.items[n])
            .filter(|i| !i.hidden && !i.locked)
            .map(|i| i.id)
            .collect();
        if !gone.is_empty() {
            self.change(|items| {
                items.retain(|i| !gone.contains(&i.id));
                Ok(())
            })?;
        }
        Ok(gone.len())
    }

    /// Add copies moved by `offset`, keeping their groups apart from the
    /// originals, and select them. Copies share the stored files.
    fn add_copies(&mut self, mut copies: Vec<Item>, offset: Pt) -> Result<Vec<u64>> {
        let mut groups = HashMap::new();
        for item in &mut copies {
            item.move_by(offset[0], offset[1]);
            item.id = self.alloc();
            item.locked = false;
            if let Some(group) = item.group {
                item.group = Some(*groups.entry(group).or_insert_with(|| self.alloc()));
            }
        }
        let ids: Vec<u64> = copies.iter().map(|i| i.id).collect();
        self.change(|items| {
            items.extend(copies);
            Ok(())
        })?;
        self.selection = ids.clone();
        Ok(ids)
    }

    pub fn duplicate(&mut self, offset: Pt) -> Result<Vec<u64>> {
        self.idle_only()?;
        let copies: Vec<Item> = self
            .chosen()
            .into_iter()
            .map(|n| self.doc.items[n].clone())
            .collect();
        ensure!(!copies.is_empty(), "Select something first");
        self.add_copies(copies, offset)
    }

    /// Restack the selection, keeping its own order.
    pub fn reorder(&mut self, to: Layer) -> Result<bool> {
        let chosen: HashSet<u64> = self.selection.iter().copied().collect();
        ensure!(!chosen.is_empty(), "Select something first");
        self.change(|items| {
            let on = |i: &Item| chosen.contains(&i.id);
            match to {
                Layer::Front => items.sort_by_key(|i| on(i)),
                Layer::Back => items.sort_by_key(|i| !on(i)),
                Layer::Forward => {
                    for n in (1..items.len()).rev() {
                        if on(&items[n - 1]) && !on(&items[n]) {
                            items.swap(n - 1, n);
                        }
                    }
                }
                Layer::Backward => {
                    for n in 1..items.len() {
                        if on(&items[n]) && !on(&items[n - 1]) {
                            items.swap(n - 1, n);
                        }
                    }
                }
            }
            Ok(())
        })
    }

    /// The selection with its files. See `Clip::gather` for doing this on a
    /// worker instead.
    pub fn copy(&self) -> Result<Clip> {
        let items: Vec<Item> = self
            .chosen()
            .into_iter()
            .map(|n| self.doc.items[n].clone())
            .collect();
        ensure!(!items.is_empty(), "Select something first");
        Clip::gather(items, &self.storage)
    }

    /// Paste centred on `at`. Without it, a little beside the originals when
    /// they are in view, else in the middle of the view.
    pub fn paste(&mut self, clip: &Clip, at: Option<Pt>) -> Result<Vec<u64>> {
        self.idle_only()?;
        let mut items = clip.items.clone();
        ensure!(!items.is_empty(), "Nothing to paste");
        for item in &items {
            item.valid()?;
        }
        let mut staged = Vec::new();
        let result = self.place_clip(clip, &mut items, at, &mut staged);
        if result.is_err() {
            for (kind, key) in staged {
                self.storage.discard(kind, &key);
            }
        }
        result
    }

    fn place_clip(
        &mut self,
        clip: &Clip,
        items: &mut Vec<Item>,
        at: Option<Pt>,
        staged: &mut Vec<(AssetKind, String)>,
    ) -> Result<Vec<u64>> {
        let files: HashMap<&str, &[u8]> = clip
            .files
            .iter()
            .map(|f| (f.key.as_str(), f.data.as_slice()))
            .collect();
        // Keys as they are on this board; None when the file is missing.
        let mut keys: HashMap<String, Option<String>> = HashMap::new();
        for item in items.iter() {
            for (kind, key) in item.assets() {
                if keys.contains_key(key) {
                    continue;
                }
                let here = self.storage.has(kind, key);
                let new = match files.get(key) {
                    None => here.then(|| key.to_owned()),
                    Some(&data) if !here => {
                        self.storage.put(kind, key, data)?;
                        staged.push((kind, key.to_owned()));
                        Some(key.to_owned())
                    }
                    Some(&data) if self.storage.bytes(kind, key)? == data => Some(key.to_owned()),
                    // Another board's file under the same name.
                    Some(&data) => {
                        let ext = key.rsplit_once('.').context("invalid asset name")?.1;
                        let fresh = self.storage.add(ext, data)?;
                        staged.push((kind, fresh.clone()));
                        Some(fresh)
                    }
                };
                keys.insert(key.to_owned(), new);
            }
        }
        for item in items.iter_mut() {
            if let Some(p) = item.picture_mut()
                && let Some(cut) = p.cut.take()
            {
                p.cut = keys.get(&cut).cloned().flatten();
            }
            let asset = match &mut item.shape {
                refdesk_core::Shape::Image(p) | refdesk_core::Shape::Video(p) => Some(&mut p.asset),
                refdesk_core::Shape::Model(m) => Some(&mut m.asset),
                _ => None,
            };
            if let Some(asset) = asset {
                *asset = keys
                    .get(asset.as_str())
                    .cloned()
                    .flatten()
                    .context("The copied files are no longer available")?;
            }
        }
        let [x, y, w, h] = bounds(items.iter().map(Item::outline)).context("Nothing to paste")?;
        let center = [x + w / 2., y + h / 2.];
        let offset = match at {
            Some(at) => [at[0] - center[0], at[1] - center[1]],
            None if inside(self.doc.view.region(self.screen), center, 0.) => {
                [28. / self.doc.view.zoom; 2]
            }
            None => [
                self.doc.view.center[0] - center[0],
                self.doc.view.center[1] - center[1],
            ],
        };
        self.add_copies(std::mem::take(items), offset)
    }

    /// Undo one earlier change while keeping what happened since. Items changed
    /// again afterwards are left alone. False when nothing was left to undo.
    pub fn take_back(&mut self, change: &Change) -> Result<bool> {
        let was: HashMap<u64, &Item> = change.was.iter().map(|(_, i)| (i.id, i)).collect();
        self.change(|items| {
            items.retain_mut(|item| {
                if change.now.get(&item.id) != Some(item) {
                    return true;
                }
                match was.get(&item.id) {
                    Some(&before) => {
                        *item = before.clone();
                        true
                    }
                    None => false,
                }
            });
            // Deleted items return to their old place in the stack.
            let present: HashSet<u64> = items.iter().map(|i| i.id).collect();
            for (n, item) in &change.was {
                if !change.now.contains_key(&item.id) && !present.contains(&item.id) {
                    items.insert((*n).min(items.len()), item.clone());
                }
            }
            Ok(())
        })
    }
}
