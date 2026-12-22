mod archive;
mod arrange;
mod assets;
mod board;
mod bridge;
mod platform;
mod project;
mod render;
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
        Some("mcp") => bridge::serve(),
        Some("-h" | "--help") => {
            println!(
                "refdesk                         Open the shared window\nrefdesk NAME.refdesk            Open a portable file or legacy directory\nrefdesk pack DIR NAME.refdesk   Package a directory or compact a file\nrefdesk unpack FILE DIR         Restore an editable directory\nrefdesk build NAME.refdesk DIR  Create a project from an image tree\nrefdesk mcp                     Start a stdio MCP server\nrefdesk board_read              Inspect the live board\nrefdesk board_view [JSON]       Write PNG to stdout\nrefdesk board_edit JSON         Apply an undoable batch\nrefdesk board_focus [JSON]      Frame selection or fit all\nrefdesk board_history JSON      Undo or redo"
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
