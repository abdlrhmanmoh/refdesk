//! What the person chose for this computer, in `settings.json` in the data
//! folder. Boards never carry it.

use crate::theme::{Look, Pane, Side};
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{Mutex, PoisonError},
};

/// What an AI is told while they are off.
pub const AI_OFF: &str = "The person has AI assistants switched off in Refdesk, so nothing was read or changed. Tell them \
                          that they can switch them on under Settings, in the menu with the board's name. Do not try \
                          again until they say so.";

fn read(home: &Path) -> Map<String, Value> {
    let text = fs::read(home.join("settings.json")).unwrap_or_default();
    match serde_json::from_slice(&text) {
        Ok(Value::Object(all)) => all,
        _ => Map::new(),
    }
}

/// Whether AI assistants may work with Refdesk. `None` as long as the person has
/// not chosen, which the window takes for no: it is theirs to switch on.
pub fn ai(home: &Path) -> Option<bool> {
    // Anything but a clear yes is a no.
    read(home).get("ai").map(|ai| *ai == Value::Bool(true))
}

pub fn set_ai(home: &Path, on: bool) -> Result<()> {
    write(home, &[("ai", on.into())])
}

/// Whether the person wants to be asked before an AI has Refdesk read a file outside
/// the board's folder.
pub fn asks_files(home: &Path) -> bool {
    read(home).get("ask_files") == Some(&Value::Bool(true))
}

pub fn set_asks_files(home: &Path, asks: bool) -> Result<()> {
    write(home, &[("ask_files", asks.into())])
}

/// How the window looks.
pub fn look(home: &Path) -> Look {
    let all = read(home);
    let name = all.get("colors").and_then(Value::as_str);
    let size = all.get("size").and_then(Value::as_u64);
    let look = Look::default().named(name.unwrap_or_default());
    Look {
        pane: pane(all.get("pane").unwrap_or(&Value::Null)),
        ..look.sized(size.unwrap_or_default())
    }
}

fn pane(kept: &Value) -> Pane {
    let usual = Pane::default();
    let side = Side::ALL.into_iter().find(|s| kept["side"] == s.name());
    let points = |name: &str| u32::try_from(kept[name].as_u64()?).ok();
    let within = |name, range: std::ops::RangeInclusive<u32>, usual| {
        points(name).filter(|n| range.contains(n)).unwrap_or(usual)
    };
    Pane {
        side: side.unwrap_or(usual.side),
        open: kept["open"] == true,
        width: within("width", Pane::WIDTH, usual.width),
        height: within("height", Pane::HEIGHT, usual.height),
    }
}

pub fn set_look(home: &Path, look: Look) -> Result<()> {
    let (colors, size) = (look.name().into(), look.size.into());
    let pane = json!({"side": look.pane.side.name(), "open": look.pane.open,
        "width": look.pane.width, "height": look.pane.height});
    write(home, &[("colors", colors), ("size", size), ("pane", pane)])
}

fn write(home: &Path, settings: &[(&str, Value)]) -> Result<()> {
    // One after the other, as each keeps what the file has.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let write = || -> Result<()> {
        // What another version wrote there stays.
        let mut all = read(home);
        for (name, value) in settings {
            all.insert((*name).into(), value.clone());
        }
        fs::create_dir_all(home)?;
        let mut file = tempfile::NamedTempFile::new_in(home)?;
        file.write_all(&serde_json::to_vec_pretty(&all)?)?;
        file.persist(home.join("settings.json"))?;
        Ok(())
    };
    write().context("Your choice could not be saved, so it only holds until you close Refdesk")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_but_a_clear_yes_lets_an_ai_in() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("not/yet");
        assert_eq!(ai(&home), None);
        set_ai(&home, true).unwrap();
        assert_eq!(ai(&home), Some(true));
        let file = home.join("settings.json");
        for (text, is) in [
            (r#"{"ai": "yes"}"#, Some(false)),
            (r#"{"ai": null}"#, Some(false)),
            (r#"{"gpu": true}"#, None),
            ("damaged", None),
        ] {
            fs::write(&file, text).unwrap();
            assert_eq!(ai(&home), is, "{text}");
        }
        fs::write(&file, r#"{"gpu": false}"#).unwrap();
        set_ai(&home, false).unwrap();
        assert_eq!(ai(&home), Some(false));
        assert_eq!(read(&home)["gpu"], Value::Bool(false), "kept");
        assert!(!asks_files(&home));
        set_asks_files(&home, true).unwrap();
        assert!(asks_files(&home) && ai(&home) == Some(false));
    }

    #[test]
    fn the_look_is_kept_and_nonsense_is_the_usual_one() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        assert!(look(home) == Look::default());
        set_ai(home, true).unwrap();
        let mine = Look::default().named("Rosé Pine").sized(125);
        set_look(home, mine).unwrap();
        assert!(look(home) == mine && ai(home) == Some(true));
        let pane = Pane {
            side: Side::Bottom,
            open: true,
            width: 400,
            height: 300,
        };
        set_look(home, Look { pane, ..mine }).unwrap();
        assert_eq!(look(home).pane, pane);
        let odd = r#"{"pane": {"side": "Top", "open": 1, "width": 9000, "height": -3}}"#;
        fs::write(home.join("settings.json"), odd).unwrap();
        assert_eq!(look(home).pane, Pane::default());
        for (text, name, size) in [
            (r#"{"colors": "Nord"}"#, "Nord", 100),
            (r#"{"colors": 3, "size": 150}"#, Look::SYSTEM, 150),
            (r#"{"colors": "Beige", "size": 1000}"#, Look::SYSTEM, 100),
            (r#"{"size": "125"}"#, Look::SYSTEM, 100),
        ] {
            fs::write(home.join("settings.json"), text).unwrap();
            let look = look(home);
            assert_eq!((look.name(), look.size), (name, size), "{text}");
        }
    }
}
