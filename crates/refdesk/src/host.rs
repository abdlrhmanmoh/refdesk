//! The board side of the MCP protocol: tool calls on the engine `Board`.
//!
//! The window, the headless stdio server and the one-shot CLI all run the
//! same [`handle`] function, so automation never forks the UI code path.

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use refdesk_core::{BG, Shape, View, bounds};
use refdesk_engine::{
    assets,
    board::{Board, By, Op},
};
use refdesk_mcp::{Agent, Host, Reply, Stop};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

pub struct BoardHost {
    pub board: Arc<Mutex<Board>>,
    /// One short message for the person, set by `board_say` and edit `say`.
    pub say: Arc<Mutex<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host for BoardHost {
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        if tool == "board_watch" {
            return Ok(self.watch(args, stop));
        }
        let mut board = lock(&self.board);
        handle(&mut board, &self.say, &agent.name, tool, &args).map_err(|e| format!("{e:#}"))
    }
}

/// The window's host: the same calls, followed by a wake-up when one changed
/// something the window shows. The window sleeps until then.
pub struct Waking {
    pub host: BoardHost,
    pub wake: Box<dyn Fn() + Send + Sync>,
}

impl Host for Waking {
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        // A watch changes nothing, but others may while it waits.
        if tool == "board_watch" {
            return self.host.call(agent, tool, args, stop);
        }
        let before = self.host.shown();
        // A failed call may still have left a message, so compare either way.
        let reply = self.host.call(agent, tool, args, stop);
        if self.host.shown() != before {
            (self.wake)();
        }
        reply
    }
}

impl BoardHost {
    /// Revision (items and background), selection, camera and message.
    fn shown(&self) -> (u64, Vec<u64>, [f64; 3], String) {
        let board = lock(&self.board);
        let view = board.doc.view;
        let camera = [view.center[0], view.center[1], view.zoom];
        let (revision, selection) = (board.doc.revision, board.selection.clone());
        drop(board);
        (revision, selection, camera, lock(&self.say).clone())
    }

    fn watch(&self, args: Value, stop: &Stop) -> Reply {
        let secs = args["seconds"].as_u64().unwrap_or(25).clamp(1, 50);
        let deadline = Instant::now() + Duration::from_secs(secs);
        let seen = {
            let board = lock(&self.board);
            (board.doc.revision, board.selection.clone())
        };
        loop {
            if stop.is_set() {
                return Reply::json(&json!({"changed": false, "stopped": true}));
            }
            // Only the person's doings count: `say` is what an AI told them.
            let changed = {
                let board = lock(&self.board);
                board.doc.revision != seen.0 || board.selection != seen.1
            };
            if changed {
                let mut board = lock(&self.board);
                return handle(&mut board, &self.say, "", "board_view", &json!({}))
                    .unwrap_or_else(|_| Reply::text("the board changed"));
            }
            if Instant::now() >= deadline {
                return Reply::json(&json!({"changed": false}));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn check_revision(board: &Board, args: &Value) -> Result<()> {
    if let Some(v) = args.get("revision") {
        ensure!(
            v.as_u64() == Some(board.doc.revision),
            "Board changed. Read again before editing."
        );
    }
    Ok(())
}

pub fn handle(
    board: &mut Board,
    say: &Arc<Mutex<String>>,
    agent_name: &str,
    tool: &str,
    args: &Value,
) -> Result<Reply> {
    check_revision(board, args)?;
    match tool {
        "board_read" => {
            let mut state = board.state(
                args["offset"].as_u64().unwrap_or(0) as usize,
                args["limit"].as_u64().unwrap_or(200) as usize,
                args["search"].as_str(),
            );
            if let Some(ids) = args["ids"].as_array() {
                if let Some(items) = state["items"].as_array_mut() {
                    items.retain(|it| ids.iter().any(|id| id.as_u64() == it["id"].as_u64()));
                }
            }
            Ok(Reply::json(&state))
        }
        "board_view" => view(board, args),
        "board_edit" => {
            let ops: Vec<Op> =
                serde_json::from_value(args["ops"].clone()).context("expected ops")?;
            ensure!((1..=512).contains(&ops.len()), "expected 1-512 operations");
            if let Some(text) = args["say"].as_str() {
                *lock(say) = text.to_string();
            }
            let ids = board.edit(ops, By::agent(agent_name))?;
            if args["fit"] == true {
                board.focus(None)?;
            }
            Ok(Reply::json(
                &json!({"ids": ids, "revision": board.doc.revision, "bounds": board.area()}),
            ))
        }
        "board_focus" => {
            let targets = ["id", "view", "group", "region"]
                .into_iter()
                .filter(|k| args.get(k).is_some())
                .count();
            ensure!(targets <= 1, "Choose only one of id, view, group or region");
            if let Some(id) = args.get("id") {
                board.focus(Some(id.as_u64().context("expected an item id")?))?;
            } else if let Some(view) = args.get("view") {
                board.recall_view(view.as_str().context("expected a view name")?)?;
            } else if let Some(group) = args.get("group") {
                board.focus_group(group.as_str().context("expected a group path")?)?;
            } else if let Some(region) = args.get("region") {
                let region: refdesk_core::Rect = serde_json::from_value(region.clone())?;
                board.doc.view = View::fit(region, board.screen, 32.);
            } else {
                board.focus(None)?;
            }
            board.save()?;
            Ok(Reply::json(&json!({
                "revision": board.doc.revision,
                "viewport": board.doc.view.region(board.screen),
            })))
        }
        "board_history" => {
            let direction = args["direction"].as_str().context("Specify undo or redo")?;
            ensure!(matches!(direction, "undo" | "redo"), "Specify undo or redo");
            board.history(direction == "redo")?;
            Ok(Reply::json(&json!({"revision": board.doc.revision})))
        }
        "board_say" => {
            let text = args["text"].as_str().context("expected text")?;
            ensure!(
                !text.is_empty() && text.len() <= 1000,
                "text must be 1-1000 characters"
            );
            *lock(say) = text.to_string();
            Ok(Reply::json(&json!({"said": text})))
        }
        "board_add_image" => add_image(board, args),
        _ => bail!("Unknown tool: {tool}"),
    }
}

fn view(board: &Board, args: &Value) -> Result<Reply> {
    let width = args["width"].as_u64().unwrap_or(1100).clamp(128, 2560) as f64;
    let viewport = board.doc.view.region(board.screen);
    let (items, region, margin): (Vec<&refdesk_core::Item>, _, f64) =
        if let Some(id) = args["id"].as_u64() {
            let item = &board.doc.items[board.index(id)?];
            ensure!(
                matches!(item.shape, Shape::Image(refdesk_core::Picture { .. })),
                "id must be a reference image"
            );
            (vec![item], item.bounds, 0.)
        } else if let Some(ids) = args["ids"].as_array() {
            let wanted: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
            let items: Vec<_> = board
                .doc
                .items
                .iter()
                .filter(|i| wanted.contains(&i.id))
                .collect();
            let region = bounds(items.iter().map(|i| i.ink_bounds())).unwrap_or(viewport);
            (items, region, 32.)
        } else if args["all"] == true {
            (
                board.doc.items.iter().collect(),
                board.area().unwrap_or(viewport),
                32.,
            )
        } else if let Some(region) = args.get("region") {
            let region: refdesk_core::Rect = serde_json::from_value(region.clone())?;
            (board.doc.items.iter().collect(), region, 0.)
        } else {
            (board.doc.items.iter().collect(), viewport, 0.)
        };
    let [_, _, rw, rh] = region;
    let size = [
        width,
        ((width - 2. * margin) * rh.max(1.) / rw.max(1.) + 2. * margin)
            .round()
            .clamp(100., 2048.),
    ];
    let pixels = size.map(|v| v.max(1.) as u32);
    let view = View::fit(region, size, margin);
    let owned: Vec<refdesk_core::Item> = items.iter().map(|i| (*i).clone()).collect();
    let scene = refdesk_render::Scene {
        items: &owned,
        view,
        size: pixels,
        background: Some(board.doc.background.as_deref().unwrap_or(BG)),
        max_side: 2048,
    };
    let picture = refdesk_render::render(&scene, &board.storage)
        .with_context(|| format!("drawing the board view"))?;
    let png = refdesk_render::png(&picture)?;
    Ok(Reply::json(
        &json!({"region": view.region(size), "pixels": pixels, "revision": board.doc.revision}),
    )
    .picture("image/png", png))
}

fn add_image(board: &mut Board, args: &Value) -> Result<Reply> {
    let width = args["width"].as_f64();
    let at = match (args["x"].as_f64(), args["y"].as_f64()) {
        (Some(x), Some(y)) => Some([x, y]),
        _ => None,
    };
    let mut items = if let Some(path) = args["path"].as_str() {
        assets::import(&board.storage, Path::new(path), width)
            .with_context(|| format!("reading {path}"))?
    } else if let Some(svg) = args["svg"].as_str() {
        assets::import_bytes(&board.storage, "drawing.svg", svg.as_bytes(), width)?
    } else if let Some(data) = args["data"].as_str() {
        let bytes = B64.decode(data).context("expected base64 data")?;
        let name = sniff_name(&bytes);
        assets::import_bytes(&board.storage, name, &bytes, width)?
    } else if args.get("url").is_some() {
        bail!("web addresses are not fetched in this build; download the picture first");
    } else {
        bail!("expected one of path, svg, data or url");
    };
    let result = board.add_new(std::mem::take(&mut items), at);
    match result {
        Ok(ids) => Ok(Reply::json(
            &json!({"ids": ids, "revision": board.doc.revision}),
        )),
        Err(e) => {
            assets::discard(&board.storage, items.iter());
            Err(e)
        }
    }
}

fn sniff_name(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image.png"
    } else if bytes.starts_with(b"GIF8") {
        "image.gif"
    } else if bytes.starts_with(b"RIFF") {
        "image.webp"
    } else {
        "image.jpg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_to_the_person_is_not_news_for_board_watch() {
        let dir = tempfile::tempdir().unwrap();
        let host = BoardHost {
            board: Arc::new(Mutex::new(Board::open(dir.path().to_owned()).unwrap())),
            say: Arc::default(),
        };
        let agent = Agent {
            id: "test".into(),
            name: "Test".into(),
        };
        let call = |tool: &str, args| host.call(&agent, tool, args, &Stop::default()).unwrap();
        call("board_say", json!({"text": "Is this what you meant?"}));
        let started = Instant::now();
        let reply = call("board_watch", json!({"seconds": 1}));
        assert_eq!(reply.text, [r#"{"changed":false}"#]);
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert_eq!(*lock(&host.say), "Is this what you meant?", "still shown");
        // Nor is it passed off as a message from the person.
        let state: Value = serde_json::from_str(&call("board_read", json!({})).text[0]).unwrap();
        assert!(state.get("message").is_none());

        // What the person does still ends the wait.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                lock(&host.board).selection = vec![7];
            });
            let reply = call("board_watch", json!({"seconds": 10}));
            assert_eq!(reply.pictures.len(), 1);
            assert!(reply.text.iter().all(|t| !t.contains("you meant")));
        });
    }
}
