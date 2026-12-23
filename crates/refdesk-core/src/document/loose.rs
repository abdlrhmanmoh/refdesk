//! Opens a board with damage, leaving out what cannot be read, so that one bad
//! item never locks someone out. Follows `parseDoc(doc, true)` of the web version.
use super::{Comment, Document, Message, Navigation, V1, V2, check_view, checked_name, group_path};
use crate::{Item, View, clean_ink, clean_pose, valid_color};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::{collections::HashSet, sync::Arc};

/// The document and the number of items that had to be left out.
pub(super) fn parse(bytes: &[u8]) -> Result<(Document, usize)> {
    if let Ok(doc) = serde_json::from_slice::<Document>(bytes)
        && doc.validate().is_ok()
    {
        return Ok((doc, 0));
    }
    let mut value: Value = serde_json::from_slice(bytes).context("board.json is damaged")?;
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
    let mut items: Vec<Item> = Vec::with_capacity(raw.len());
    let mut seen = HashSet::new();
    let mut twins = Vec::new();
    let (mut lost, mut top) = (0, 0);
    for raw in raw {
        let Some(item) = read_item(raw) else {
            lost += 1;
            continue;
        };
        if seen.insert(item.id) {
            top = top.max(item.id);
        } else {
            twins.push(items.len());
        }
        items.push(item);
    }
    ensure!(
        lost == 0 || !items.is_empty(),
        "This board is damaged and nothing on it could be read"
    );
    for n in twins {
        top += 1;
        items[n].id = top;
        seen.insert(top);
    }
    let comments = comments(root.get("comments"), &mut seen);
    top = comments.iter().map(|c| c.id).fold(top, u64::max);
    let navigation = navigation(root.get("navigation"), &items);
    let number = |key: &str| root.get(key).and_then(Value::as_u64);
    let view = root
        .get("view")
        .and_then(|v| serde_json::from_value::<View>(v.clone()).ok())
        .filter(|&v| check_view(v).is_ok())
        .map(|v| View {
            zoom: v.zoom.clamp(0.001, 64.),
            ..v
        })
        .unwrap_or_else(View::new);
    let doc = Document {
        format: format.into(),
        items: Arc::new(items),
        navigation: Arc::new(navigation),
        comments: Arc::new(comments),
        background: root
            .get("background")
            .and_then(Value::as_str)
            .filter(|c| valid_color(c))
            .map(str::to_owned),
        next: (top + 1).max(number("next").unwrap_or(1)),
        view,
        revision: number("revision").unwrap_or(0),
    };
    doc.validate()?;
    Ok((doc, lost))
}

/// Optional details that are wrong are dropped before the item is judged.
fn read_item(mut raw: Value) -> Option<Item> {
    repair(raw.as_object_mut()?);
    let item: Item = serde_json::from_value(raw).ok()?;
    (item.id > 0 && item.valid().is_ok()).then_some(item)
}

fn repair(item: &mut Map<String, Value>) {
    item.retain(|_, v| !v.is_null());
    if let Some(turns) = item.get("turns").and_then(Value::as_f64) {
        item.insert("turns".into(), (turns as i64).rem_euclid(4).into());
    }
    let pair = |v: &Value| {
        v.as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().all(|v| v.as_u64().is_some_and(|v| v > 0)))
    };
    if item.get("pixels").is_some_and(|v| !pair(v)) {
        item.remove("pixels");
    }
    for key in ["camera", "light"] {
        if let Some(value) = item.get_mut(key) {
            match value.as_object_mut() {
                Some(fields) => fields.retain(|_, v| v.is_number()),
                None => *value = Value::Object(Map::new()),
            }
        }
    }
    if let Some(value) = item.remove("pose")
        && let Some(pose) = clean_pose(&value)
        && let Ok(pose) = serde_json::to_value(pose)
    {
        item.insert("pose".into(), pose);
    }
    if let Some(value) = item.remove("ink")
        && let Some(ink) = clean_ink(&value)
        && let Ok(ink) = serde_json::to_value(ink)
    {
        item.insert("ink".into(), ink);
    }
    if item
        .get("time")
        .is_some_and(|v| v.as_f64().is_none_or(|t| t < 0.))
    {
        item.remove("time");
    }
    if item.get("group").is_some_and(|v| v.as_u64().is_none()) {
        item.remove("group");
    }
}

/// At most 2000 threads of 500 messages; unreadable ones are skipped.
fn comments(value: Option<&Value>, seen: &mut HashSet<u64>) -> Vec<Comment> {
    let line = |v: &Value, n: usize| -> String {
        v.as_str()
            .unwrap_or_default()
            .chars()
            .filter(|&c| c != '\0')
            .take(n)
            .collect()
    };
    let point = |v: &Value| serde_json::from_value::<[f64; 2]>(v.clone()).ok();
    let mut out = Vec::new();
    for c in value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(2000)
    {
        let (Some(id), Some(at), Some(thread)) =
            (c["id"].as_u64(), point(&c["at"]), c["thread"].as_array())
        else {
            continue;
        };
        let thread: Vec<Message> = thread
            .iter()
            .take(500)
            .filter(|m| !line(&m["text"], 4000).trim().is_empty())
            .map(|m| Message {
                by: line(&m["by"], 60),
                text: line(&m["text"], 4000),
                time: m["time"].as_f64().unwrap_or(0.),
            })
            .collect();
        if id == 0 || thread.is_empty() || !seen.insert(id) {
            continue;
        }
        let pin = c["on"].as_u64().zip(point(&c["uv"]));
        out.push(Comment {
            id,
            at,
            on: pin.map(|p| p.0),
            uv: pin.map(|p| p.1),
            done: c["done"].as_bool().unwrap_or(false),
            thread,
        });
    }
    out
}

fn navigation(value: Option<&Value>, items: &[Item]) -> Navigation {
    let mut out: Navigation = value
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    out.views.retain(|name, &mut view| {
        checked_name(name).is_ok_and(|n| n == name) && check_view(view).is_ok()
    });
    let ids: HashSet<u64> = items.iter().map(|i| i.id).collect();
    out.groups.retain(|path, members| {
        let mut seen = HashSet::new();
        members.retain(|id| ids.contains(id) && seen.insert(*id));
        !members.is_empty() && group_path(path).is_ok_and(|p| p == path)
    });
    out
}
