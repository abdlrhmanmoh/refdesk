//! Preferences for this computer. Boards never carry them.
use crate::data_dir;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Draw the board with the GPU when there is a driver for it.
    pub gpu: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self { gpu: true }
    }
}
/// A missing or damaged file must never keep a board from opening.
pub fn load() -> Settings {
    load_from(&data_dir())
}
pub fn save(settings: Settings) -> Result<()> {
    save_to(&data_dir(), settings)
}
fn load_from(dir: &Path) -> Settings {
    fs::read(dir.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
fn save_to(dir: &Path, settings: Settings) -> Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(
        dir.join("settings.json"),
        serde_json::to_vec_pretty(&settings)?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_missing_fields_keep_the_defaults() -> Result<()> {
        assert!(serde_json::from_str::<Settings>("{}")?.gpu);
        let off = serde_json::from_str::<Settings>(r#"{"gpu":false,"later":1}"#)?;
        assert_eq!(off, Settings { gpu: false });
        let dir = tempfile::tempdir()?;
        assert!(load_from(dir.path()).gpu);
        save_to(dir.path(), off)?;
        assert_eq!(load_from(dir.path()), off);
        fs::write(dir.path().join("settings.json"), "{")?;
        assert!(load_from(dir.path()).gpu);
        Ok(())
    }
}
