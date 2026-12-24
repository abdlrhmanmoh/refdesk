//! What to tell a person about a board that was not read in full: what was
//! damaged, and, apart from that, what a newer version of Refdesk wrote.
use refdesk_engine::board::Board;

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Damaged parts, which are gone from the board as it is shown.
pub fn damaged(board: &Board, name: &str) -> Option<String> {
    let what = match board.lost {
        0 => return None,
        1 => format!("1 damaged item in {name} could not be read and is not shown."),
        n => format!("{n} damaged items in {name} could not be read and are not shown."),
    };
    Some(what)
}

/// Items of unknown kinds, which are kept.
pub fn unseen(board: &Board, name: &str) -> Option<String> {
    let n = board.doc.unknown_items();
    let items = count(n, "item", "items");
    let (was, is) = if n == 1 {
        ("was", "It is")
    } else {
        ("were", "They are")
    };
    (n > 0).then(|| {
        format!("{items} in {name} {was} made by a newer Refdesk. {is} not shown here, but kept.")
    })
}

/// What a newer version wrote and this one drops when it saves.
pub fn dropped(board: &Board, name: &str) -> Option<String> {
    let n = board.newer;
    let details = count(n, "detail", "details");
    let comes = if n == 1 { "comes" } else { "come" };
    (n > 0).then(|| format!("{details} in {name} {comes} from a newer Refdesk and cannot be kept."))
}

/// Pictures whose files could not be read when a board was written to a new file.
pub fn unreadable(lost: usize) -> Option<String> {
    match lost {
        0 => None,
        1 => Some("1 picture could not be saved: its file is missing or damaged.".into()),
        n => Some(format!(
            "{n} pictures could not be saved: their files are missing or damaged."
        )),
    }
}

/// For the command line and headless MCP: all of the above on stderr, as stdout
/// is for results.
pub fn report(board: &Board) {
    let name = board.root.display().to_string();
    let lines = [
        damaged(board, &name),
        unseen(board, &name),
        dropped(board, &name),
    ];
    for line in lines.into_iter().flatten() {
        eprintln!("{line}");
    }
}

/// Where the original went, once the board has been saved over.
pub fn report_copy(board: &Board) {
    if let Some(copy) = board.rescue_copy() {
        eprintln!("The original is kept at {}.", copy.display());
    }
}
