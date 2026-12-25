//! How much memory a JSON text needs, counted before it is parsed. As values a
//! text can be more than a hundred times as large: `{"":0}` takes 650 bytes, so
//! 128 MB of it would take all memory there is.

/// The most that the values of one text may take. A board.json of the largest
/// size, as Refdesk writes it, needs less.
const MOST: usize = 1 << 30;
/// No text grows more than this.
const GROWTH: usize = 256;
/// Where `serde_json` stops.
const DEPTH: usize = 128;

const VALUE: usize = size_of::<serde_json::Value>();
/// Names and values are kept in nodes of this size. The first takes 11 of them.
/// Names that come in order leave the others half empty.
const NODE: usize = 11 * (size_of::<String>() + VALUE) + 16;

/// Whether `text` may be parsed into [`serde_json::Value`]s.
pub fn json_fits(text: &[u8]) -> bool {
    fits(text, false)
}

/// The same for a sound board, whose lines are read into plain numbers.
pub(crate) fn board_fits(text: &[u8]) -> bool {
    fits(text, true)
}

struct Level {
    object: bool,
    count: usize,
    /// The points of a line, or their pressure.
    plain: bool,
}

fn fits(text: &[u8], board: bool) -> bool {
    text.len() <= MOST / GROWTH || (text.len() <= MOST && weight(text, board) <= MOST)
}

fn weight(text: &[u8], board: bool) -> usize {
    let mut open: Vec<Level> = Vec::new();
    let mut total = VALUE;
    // The last text, which is a name when a colon follows.
    let mut last = &text[..0];
    let (mut in_items, mut plain) = (false, false);
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        at += 1;
        if byte.is_ascii_whitespace() {
            continue;
        }
        if let Some(level) = open.last_mut()
            && (byte == b',' || level.count == 0 && !b"]}".contains(&byte))
        {
            level.count += 1;
            total += match (level.object, level.count) {
                _ if level.plain => 2 * size_of::<f64>(),
                (true, n) if n == 1 || n > 11 && n % 6 == 0 => NODE,
                (true, _) => 0,
                // A list has room for 4, then for twice as many each time.
                (false, 1) => 4 * VALUE,
                (false, n) if n > 4 && (n - 1).is_power_of_two() => (n - 1) * VALUE,
                (false, _) => 0,
            };
        }
        match byte {
            b'"' => {
                let start = at;
                while let Some(&byte) = text.get(at)
                    && byte != b'"'
                {
                    at += if byte == b'\\' { 2 } else { 1 };
                }
                last = text.get(start..at).unwrap_or_default();
                total += last.len();
                at += 1;
            }
            b':' => match open.len() {
                1 => in_items = last == b"items",
                3 => plain = board && in_items && (last == b"points" || last == b"pressure"),
                _ => {}
            },
            b'[' | b'{' => {
                if open.len() == DEPTH {
                    break;
                }
                let plain = plain && open.len() >= 3;
                let object = byte == b'{';
                open.push(Level {
                    object,
                    count: 0,
                    plain: plain && !object,
                });
            }
            b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(items: &str) -> String {
        format!(r#"{{"items":[{items}]}}"#)
    }

    #[test]
    fn values_weigh_what_they_take() {
        assert_eq!(weight(b"7", false), VALUE);
        assert_eq!(weight(b"[1, 2]", false), 5 * VALUE);
        assert_eq!(weight(b"[1, 2, 3, 4, 5]", false), 9 * VALUE);
        assert_eq!(weight(br#" { "a\"" : 0 } "#, false), VALUE + NODE + 3);
        assert_eq!(weight(b"[ ]", false), VALUE);
        let names = |n| format!("{{{}}}", vec![r#""":0"#; n].join(","));
        for (count, nodes) in [(11, 1), (12, 2), (17, 2), (18, 3)] {
            assert_eq!(weight(names(count).as_bytes(), false), VALUE + nodes * NODE);
        }
        // Nothing in a text counts but its length.
        assert_eq!(weight(br#""[1,2,{""#, false), VALUE + 6);
    }

    #[test]
    fn points_count_less_only_where_a_sound_board_has_them() {
        let points = "[1,2],".repeat(1000) + "[3,4]";
        let line = |name: &str| doc(&format!(r#"{{"{name}":[{points}]}}"#));
        let heavy = weight(line("points").as_bytes(), false);
        assert!(heavy > 1000 * 5 * VALUE);
        assert!(weight(line("points").as_bytes(), true) < heavy / 3);
        for other in [
            line("pointz"),
            line("points").replace("items", "itemz"),
            doc(&format!(r#"{{"points":1,"x":[{points}]}}"#)),
            doc(&format!(r#"{{"x":{{"points":[{points}]}}}}"#)),
        ] {
            assert!(weight(other.as_bytes(), true) > heavy / 2, "{other:.60}");
        }
    }

    #[test]
    fn a_text_that_ends_early_is_no_surprise() {
        let text = r#"{"items":[{"points":[[1,2],[3,"\"#;
        for end in 0..=text.len() {
            weight(&text.as_bytes()[..end], true);
        }
        weight(b"]]]}},,,::[", true);
    }

    #[test]
    fn a_board_of_the_largest_size_fits() {
        let most = crate::archive::MAX_DOC as usize;
        // As Refdesk writes them. Also when it is damaged, and all of it is kept
        // as values.
        let picture = r##"{"id":123456,"bounds":[1234.5678,1234.5678,480.0,360.0],"color":"#ffe4a1","size":1.0,"kind":"image","asset":"1766649600000000000-12345.png","name":"Handle.jpg","pixels":[4000,3000],"turns":0,"mirror":false}"##;
        let line = format!(
            r##"{{"id":123456,"bounds":[1.0,1.0,1.0,1.0],"color":"#ffe4a1","size":1.0,"kind":"stroke","points":[{}]}}"##,
            vec!["[1234.567890123456,-987.6543210987654]"; 2000].join(",")
        );
        for item in [picture, &line] {
            let some = 100;
            let text = doc(&vec![item; some].join(","));
            assert!(weight(text.as_bytes(), false) / some * (most / item.len()) < MOST);
        }
    }
}
