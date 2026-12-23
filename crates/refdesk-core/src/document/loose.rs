//! Opens a board with damage, leaving out what cannot be read, so that one bad
//! record never locks someone out. Follows `parseDoc(doc, true)` of the web
//! version, but counts everything it leaves out or replaces: the editor only
//! keeps a copy of the original when that count is above zero.
use super::{
    Comment, Document, Message, Navigation, V1, V2, check_view, checked_name, group_path,
    strict::{self, MAX_COUNT, MAX_ID},
};
use crate::{INK_MAX, Item, View, clean_ink, clean_pose, parse, valid_color};
use anyhow::{Context, Result, bail, ensure};
use serde::{
    Deserialize,
    de::{self, DeserializeSeed},
};
use serde_json::{Map, Value};
use std::{collections::HashSet, fmt, sync::Arc};

const MAX_THREADS: usize = 2000;
const MAX_REPLIES: usize = 500;

/// The document and the number of records and values that were left out or
/// replaced.
pub(super) fn parse(bytes: &[u8]) -> Result<(Document, usize)> {
    if let Some(doc) = strict::parse(bytes) {
        return Ok((doc, 0));
    }
    let mut lost = 0;
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let mut value = Counted(&mut lost)
        .deserialize(&mut input)
        .and_then(|value| input.end().map(|()| value))
        .context("board.json is damaged")?;
    let root = value
        .as_object_mut()
        .context("This file does not contain a Refdesk board")?;
    let format = match root.get("format") {
        None => V1,
        Some(Value::String(f)) if f == V1 => V1,
        Some(Value::String(f)) if f == V2 => V2,
        _ => bail!("This board was made by a newer version of Refdesk"),
    };
    let Some(Value::Array(raw)) = root.remove("items") else {
        bail!("This file does not contain a Refdesk board")
    };
    lost += unknown(
        root,
        &[
            "format",
            "navigation",
            "comments",
            "background",
            "next",
            "view",
            "revision",
        ],
    );
    let mut items: Vec<Item> = Vec::with_capacity(raw.len());
    let mut seen = HashSet::new();
    let mut twins = Vec::new();
    let (mut gone, mut top) = (0, 0);
    for raw in raw {
        let Some(item) = read_item(raw, &mut lost) else {
            gone += 1;
            continue;
        };
        if item.id <= MAX_ID && seen.insert(item.id) {
            top = top.max(item.id);
        } else {
            twins.push(items.len());
        }
        items.push(item);
    }
    ensure!(
        gone == 0 || !items.is_empty(),
        "This board is damaged and nothing on it could be read"
    );
    lost += gone + twins.len();
    for n in twins {
        top += 1;
        items[n].id = top;
        seen.insert(top);
    }
    let comments = comments(root.get("comments"), &mut seen, &mut top, &mut lost);
    let navigation = navigation(root.get("navigation"), &items, &mut lost);
    let view = match optional(root, "view", Some, &mut lost) {
        None => View::new(),
        Some(v) => match read_view(v, &mut lost).filter(|&v| check_view(v).is_ok()) {
            Some(v) => {
                let zoom = v.zoom.clamp(0.001, 64.);
                lost += usize::from(zoom != v.zoom);
                View { zoom, ..v }
            }
            None => {
                lost += 1;
                View::new()
            }
        },
    };
    let background = optional(
        root,
        "background",
        |v| v.as_str().filter(|c| valid_color(c)),
        &mut lost,
    )
    .map(str::to_owned);
    let count = |v: &Value| v.as_u64().filter(|&n| n <= MAX_COUNT);
    let next = match optional(root, "next", count, &mut lost) {
        Some(next) if next > top => next,
        Some(_) => {
            lost += 1;
            top + 1
        }
        None => top + 1,
    };
    let revision = optional(root, "revision", count, &mut lost).unwrap_or(0);
    let doc = Document {
        format: format.into(),
        items: Arc::new(items),
        navigation: Arc::new(navigation),
        comments: Arc::new(comments),
        background,
        next,
        view,
        revision,
    };
    doc.validate()?;
    Ok((doc, lost))
}

/// A `Value` which counts the names given twice in one object. Only the last of
/// them is kept.
struct Counted<'a>(&'a mut usize);

impl<'de> DeserializeSeed<'de> for Counted<'_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<Value, D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> de::Visitor<'de> for Counted<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(Counted(self.0))? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(Counted(self.0))?;
            if out.insert(key, value).is_some() {
                *self.0 += 1;
            }
        }
        Ok(Value::Object(out))
    }
}

/// Members of an object which this version has no use for.
fn unknown(map: &Map<String, Value>, known: &[&str]) -> usize {
    map.keys().filter(|k| !known.contains(&k.as_str())).count()
}

/// A member which may be left out. One that cannot be read is counted.
fn optional<'a, T>(
    map: &'a Map<String, Value>,
    key: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
    lost: &mut usize,
) -> Option<T> {
    let value = map.get(key).filter(|v| !v.is_null())?;
    let out = read(value);
    *lost += usize::from(out.is_none());
    out
}

/// Optional details that are wrong are dropped before the item is judged. They
/// only count when the item is kept; a dropped item is counted as a whole.
fn read_item(mut raw: Value, lost: &mut usize) -> Option<Item> {
    let changed = repair(raw.as_object_mut()?);
    let (item, stray) = parse::item(raw)?;
    (item.id > 0 && item.valid().is_ok()).then(|| {
        *lost += changed + usize::from(stray);
        item
    })
}

/// Returns how many values were left out or replaced by something else.
fn repair(item: &mut Map<String, Value>) -> usize {
    let mut changed = unknown(item, parse::ITEM_KEYS);
    item.retain(|_, v| !v.is_null());
    if let Some(turns) = item.get("turns").and_then(Value::as_f64) {
        // Whole turns more or less look the same.
        changed += usize::from((turns as i64) as f64 != turns);
        item.insert("turns".into(), (turns as i64).rem_euclid(4).into());
    }
    let pair = |v: &Value| {
        v.as_array().is_some_and(|a| {
            a.len() == 2
                && a.iter().all(|v| {
                    v.as_u64()
                        .is_some_and(|v| (1..=u32::MAX.into()).contains(&v))
                })
        })
    };
    if item.get("pixels").is_some_and(|v| !pair(v)) {
        item.remove("pixels");
        changed += 1;
    }
    for (key, known) in [
        ("camera", &["yaw", "pitch", "zoom", "fov", "x", "y"][..]),
        ("light", &["yaw", "pitch", "power"][..]),
    ] {
        if let Some(value) = item.get_mut(key) {
            match value.as_object_mut() {
                Some(fields) => fields.retain(|k, v| {
                    let known = known.contains(&k.as_str());
                    let keep = known && v.is_number();
                    changed += usize::from(!keep && !(known && v.is_null()));
                    keep
                }),
                None => {
                    *value = Value::Object(Map::new());
                    changed += 1;
                }
            }
        }
    }
    if let Some(value) = item.remove("pose") {
        let pose = clean_pose(&value);
        let joints = pose.as_ref().map(|p| &p.joints);
        let lift = pose.as_ref().and_then(|p| p.lift).unwrap_or(0.);
        match value.as_object() {
            Some(map) => {
                changed += unknown(map, &["joints", "lift"]);
                match map.get("joints") {
                    Some(Value::Object(raw)) => {
                        changed += raw
                            .iter()
                            .filter(|(name, angles)| {
                                !joints.is_some_and(|j| j.contains_key(*name)) && !at_rest(angles)
                            })
                            .count();
                    }
                    Some(Value::Null) | None => {}
                    Some(_) => changed += 1,
                }
                if map
                    .get("lift")
                    .is_some_and(|v| !v.is_null() && v.as_f64() != Some(lift))
                {
                    changed += 1;
                }
            }
            None => changed += 1,
        }
        if let Some(Ok(pose)) = pose.map(serde_json::to_value) {
            item.insert("pose".into(), pose);
        }
    }
    if let Some(value) = item.remove("ink") {
        let ink = clean_ink(&value);
        match value.as_array() {
            Some(raw) => {
                changed += raw.len() - ink.as_ref().map_or(0, Vec::len);
                // Strokes past the limits are counted above.
                for stroke in raw.iter().take(INK_MAX).filter_map(Value::as_object) {
                    changed += unknown(stroke, &["color", "size", "at"]);
                    let size = stroke.get("size").and_then(Value::as_f64);
                    changed += usize::from(size.is_some_and(|s| s > 0.3 || s > 0. && s < 0.0005));
                }
            }
            None => changed += 1,
        }
        if let Some(Ok(ink)) = ink.map(serde_json::to_value) {
            item.insert("ink".into(), ink);
        }
    }
    if item
        .get("time")
        .is_some_and(|v| v.as_f64().is_none_or(|t| t < 0.))
    {
        item.remove("time");
        changed += 1;
    }
    if item.get("group").is_some_and(|v| v.as_u64().is_none()) {
        item.remove("group");
        changed += 1;
    }
    changed
}

/// Angles which leave a joint where it is, so that nothing goes with them.
fn at_rest(angles: &Value) -> bool {
    angles.as_array().is_some_and(|a| {
        a.len() == 3 && a.iter().all(|v| v.as_f64().is_some_and(|v| v % 360. == 0.))
    })
}

/// At most 2000 threads of 500 messages. A thread with a number that is taken
/// or unusable gets a new one.
fn comments(
    value: Option<&Value>,
    seen: &mut HashSet<u64>,
    top: &mut u64,
    lost: &mut usize,
) -> Vec<Comment> {
    let list = match value {
        Some(Value::Array(list)) => list,
        Some(Value::Null) | None => return Vec::new(),
        Some(_) => {
            *lost += 1;
            return Vec::new();
        }
    };
    *lost += list.len().saturating_sub(MAX_THREADS);
    let mut out = Vec::new();
    let mut twins = Vec::new();
    for raw in list.iter().take(MAX_THREADS) {
        let Some(comment) = read_comment(raw, lost) else {
            *lost += 1;
            continue;
        };
        if (1..=MAX_ID).contains(&comment.id) && seen.insert(comment.id) {
            *top = (*top).max(comment.id);
        } else {
            twins.push(out.len());
        }
        out.push(comment);
    }
    *lost += twins.len();
    for n in twins {
        *top += 1;
        out[n].id = *top;
        seen.insert(*top);
    }
    out
}

/// The id is 0 when there is none to read.
fn read_comment(raw: &Value, lost: &mut usize) -> Option<Comment> {
    let map = raw.as_object()?;
    let point = |v| <[f64; 2]>::deserialize(v).ok();
    let at = map.get("at").and_then(point)?;
    let replies = map.get("thread")?.as_array()?;
    let mut changed = unknown(map, &["id", "at", "on", "uv", "done", "thread"])
        + replies.len().saturating_sub(MAX_REPLIES);
    let mut thread = Vec::new();
    for raw in replies.iter().take(MAX_REPLIES) {
        match read_message(raw, &mut changed) {
            Some(message) => thread.push(message),
            None => changed += 1,
        }
    }
    if thread.is_empty() {
        return None;
    }
    let comment = Comment {
        id: map.get("id").and_then(Value::as_u64).unwrap_or(0),
        at,
        on: optional(map, "on", Value::as_u64, &mut changed),
        uv: optional(map, "uv", point, &mut changed),
        done: optional(map, "done", Value::as_bool, &mut changed).unwrap_or(false),
        thread,
    };
    *lost += changed;
    Some(comment)
}

fn read_message(raw: &Value, changed: &mut usize) -> Option<Message> {
    let map = raw.as_object()?;
    let mut line = |key, limit| {
        let Some(raw) = optional(map, key, Value::as_str, changed) else {
            return String::new();
        };
        let out: String = raw.chars().filter(|&c| c != '\0').take(limit).collect();
        *changed += usize::from(out != raw);
        out
    };
    let (by, text) = (line("by", 60), line("text", 4000));
    if text.trim().is_empty() {
        return None;
    }
    let time = optional(map, "time", Value::as_f64, changed).unwrap_or(0.);
    *changed += unknown(map, &["by", "text", "time"]);
    Some(Message { by, text, time })
}

fn read_view(raw: &Value, lost: &mut usize) -> Option<View> {
    let view = View::deserialize(raw).ok()?;
    if let Some(map) = raw.as_object() {
        *lost += unknown(map, &["center", "zoom"]);
    }
    Some(view)
}

/// An object which may be left out. Anything else there is counted.
fn object<'a>(value: Option<&'a Value>, lost: &mut usize) -> Option<&'a Map<String, Value>> {
    let value = value.filter(|v| !v.is_null())?;
    *lost += usize::from(!value.is_object());
    value.as_object()
}

/// Every view and group is judged on its own.
fn navigation(value: Option<&Value>, items: &[Item], lost: &mut usize) -> Navigation {
    let mut out = Navigation::default();
    let Some(map) = object(value, lost) else {
        return out;
    };
    *lost += unknown(map, &["views", "groups"]);
    for (name, raw) in object(map.get("views"), lost).into_iter().flatten() {
        let named = checked_name(name).is_ok_and(|n| n == name);
        match read_view(raw, lost).filter(|&v| named && check_view(v).is_ok()) {
            Some(view) => {
                out.views.insert(name.clone(), view);
            }
            None => *lost += 1,
        }
    }
    let ids: HashSet<u64> = items.iter().map(|i| i.id).collect();
    for (path, raw) in object(map.get("groups"), lost).into_iter().flatten() {
        let Some(raw) = raw.as_array() else {
            *lost += 1;
            continue;
        };
        let mut seen = HashSet::new();
        let members: Vec<u64> = raw
            .iter()
            .filter_map(Value::as_u64)
            .filter(|id| ids.contains(id) && seen.insert(*id))
            .collect();
        *lost += raw.len() - members.len();
        if !members.is_empty() && group_path(path).is_ok_and(|p| p == path) {
            out.groups.insert(path.clone(), members);
        } else {
            *lost += 1;
        }
    }
    out
}
