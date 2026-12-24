//! What the person chose for this computer, in `settings.json` in the data
//! folder. Boards never carry it.

use crate::theme::Look;
use anyhow::{Context, Result};
use serde_json::{Map, Value};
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

/// How the window looks.
pub fn look(home: &Path) -> Look {
    let all = read(home);
    let name = all.get("colors").and_then(Value::as_str);
    let size = all.get("size").and_then(Value::as_u64);
    let look = Look::default().named(name.unwrap_or_default());
    look.sized(size.unwrap_or_default())
}

pub fn set_look(home: &Path, look: Look) -> Result<()> {
    let (colors, size) = (look.name().into(), look.size.into());
    write(home, &[("colors", colors), ("size", size)])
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
