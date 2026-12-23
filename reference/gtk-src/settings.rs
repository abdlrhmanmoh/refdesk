//! Preferences for this computer. Boards never carry them.
use crate::board::data_dir;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Draw the board with the GPU when GTK has a driver for it.
    pub gpu: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self { gpu: true }
    }
}
/// A missing or damaged file must never keep a board from opening.
pub fn load() -> Settings {
    fs::read(data_dir().join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
pub fn save(settings: Settings) -> Result<()> {
    let dir = data_dir();
    fs::create_dir_all(&dir)?;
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
        Ok(())
    }
}
