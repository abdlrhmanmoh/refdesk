mod archive;
mod arrange;
mod assets;
mod board;
mod bridge;
mod headless;
mod platform;
mod project;
mod render;
mod settings;
#[cfg(test)]
mod tests;
mod ui;
use anyhow::{Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::json;
use std::io::Write;
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => ui::run(None),
        Some(op @ ("pack" | "unpack")) => {
            let (Some(src), Some(dst)) = (args.next(), args.next()) else {
                bail!("refdesk {op} SOURCE DESTINATION")
            };
            project::convert(
                std::path::Path::new(&src),
                std::path::Path::new(&dst),
                op == "unpack",
            )
        }
        Some("build") => {
            let (Some(out), Some(folder)) = (args.next(), args.next()) else {
                bail!("refdesk build NAME.refdesk IMAGE_FOLDER")
            };
            project::build(out.into(), folder.into())
        }
        Some(path)
            if std::path::Path::new(path)
                .extension()
                .is_some_and(|e| e == "refdesk")
                || std::path::Path::new(path).ends_with("board.json") =>
        {
            ui::run(Some(path.into()))
        }
        Some("-b" | "--background" | "--headless") => headless::run(args),
        Some("mcp") => match (args.next().as_deref(), args.next(), args.next()) {
            (None, None, None) => bridge::serve(None),
            (Some("--headless"), Some(path), None) => headless::serve(path.into()),
            _ => bail!("refdesk mcp [--headless NAME.refdesk]"),
        },
        Some("-h" | "--help") => {
            println!(
                "refdesk                         Open the shared window
refdesk NAME.refdesk            Open a portable file or legacy board.json

refdesk -b BOARD [OPTIONS]      Run without a window (--background or --headless)
  --import PATH                 Add an image or folder (repeatable)
  --run FILE                    Apply one JSON board_edit batch (- for stdin)
  --render PNG                  Export a new full-board PNG (- for stdout)
  --read                        Print the board as JSON (default with no options)

refdesk mcp                     Connect stdio MCP to the desktop
refdesk mcp --headless BOARD    Open or create a project for standalone stdio MCP

refdesk pack DIR NAME.refdesk   Package a directory or compact a file
refdesk unpack FILE DIR         Restore an editable directory
refdesk build NAME.refdesk DIR  Create a project from an image tree

Desktop commands (require an open window):
refdesk board_read [JSON]       Inspect the live board
refdesk board_view [JSON]       Write PNG to stdout
refdesk board_edit JSON         Apply an undoable batch
refdesk board_focus [JSON]      Frame selection or fit all
refdesk board_history JSON      Undo or redo"
            );
            Ok(())
        }
        Some(name) if name.starts_with("board_") => {
            let params = match args.next() {
                Some(s) if s == "-" => serde_json::from_reader(std::io::stdin())?,
                Some(s) => serde_json::from_str(&s)?,
                None => json!({}),
            };
            let v = bridge::call(name, params)?;
            if let Some(data) = v["png"].as_str() {
                std::io::stdout().write_all(&B64.decode(data)?)?
            } else {
                println!("{v}")
            }
            Ok(())
        }
        _ => bail!("See refdesk --help"),
    }
}
