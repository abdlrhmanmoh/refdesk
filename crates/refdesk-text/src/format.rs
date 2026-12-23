//! The light formatting of notes, read the same way as `layout()` and `spans()`
//! in the web version.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Dot,
    Todo,
    Done,
}

pub(crate) struct Paragraph {
    /// Letter height in layout units.
    pub px: f32,
    pub bold: bool,
    pub indent: f32,
    pub mark: Option<Mark>,
    /// Where the text starts, after `# `, `- ` or `- [ ] `.
    pub start: usize,
}
impl Paragraph {
    pub const PLAIN: Self = Self {
        px: 20.,
        bold: false,
        indent: 0.,
        mark: None,
        start: 0,
    };
}

pub(crate) fn paragraph(line: &str) -> Paragraph {
    let plain = Paragraph::PLAIN;
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=3).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
        return Paragraph {
            px: [30., 25., 22.][hashes - 1],
            bold: true,
            start: hashes + 1,
            ..plain
        };
    }
    let body = line.trim_start();
    let Some(rest) = ["- ", "* ", "• "]
        .into_iter()
        .find_map(|p| body.strip_prefix(p))
    else {
        return plain;
    };
    let at = line.len() - rest.len();
    let checked = match rest.as_bytes() {
        [b'[', c @ (b' ' | b'x' | b'X'), b']', b' ', ..] if !body.starts_with('•') => Some(*c),
        _ => None,
    };
    match checked {
        Some(c) => Paragraph {
            mark: Some(if c == b' ' { Mark::Todo } else { Mark::Done }),
            indent: 28.,
            start: at + 4,
            ..plain
        },
        None => Paragraph {
            mark: Some(Mark::Dot),
            indent: 18.,
            start: at,
            ..plain
        },
    }
}

pub(crate) struct Span {
    /// Bytes of the source line that are shown.
    pub range: Range<usize>,
    pub bold: bool,
    pub link: bool,
}

const fn url_stop(c: char) -> bool {
    matches!(c, '<' | '>' | '"' | '\'')
}

/// Length of `http://…` at the start of `s`, up to white space or a quote.
fn url_len(s: &str) -> Option<usize> {
    let scheme = ["http://", "https://"]
        .into_iter()
        .find(|p| s.starts_with(p))?;
    let tail = &s[scheme.len()..];
    let n = tail
        .find(|c: char| c.is_whitespace() || url_stop(c))
        .unwrap_or(tail.len());
    (n > 0).then_some(scheme.len() + n)
}

/// Length of `**bold**` at the start of `s`.
fn bold_len(s: &str) -> Option<usize> {
    let tail = s.strip_prefix("**")?;
    let n = tail.find('*')?;
    (n > 0 && tail[n..].starts_with("**")).then_some(n + 4)
}

/// The shown pieces of `line[from..]`: bold markers are left out and links are
/// separate, without the punctuation that usually follows them.
pub(crate) fn spans(line: &str, from: usize, bold: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let span = |range: Range<usize>, bold, link| Span { range, bold, link };
    let (mut plain, mut at) = (from, from);
    while at < line.len() {
        let rest = &line[at..];
        let (len, strong) = if let Some(n) = bold_len(rest) {
            (n, true)
        } else if let Some(n) = url_len(rest) {
            (n, false)
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if plain < at {
            out.push(span(plain..at, bold, false));
        }
        if strong {
            out.push(span(at + 2..at + len - 2, true, false));
        } else {
            let url = &rest[..len];
            let link = url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
            let host = link.find("://").map_or(0, |n| n + 3);
            if link.len() >= host + 2 {
                out.push(span(at..at + link.len(), bold, true));
                if link.len() < len {
                    out.push(span(at + link.len()..at + len, bold, false));
                }
            } else {
                out.push(span(at..at + len, bold, false));
            }
        }
        at += len;
        plain = at;
    }
    if plain < line.len() {
        out.push(span(plain..line.len(), bold, false));
    }
    out
}

/// Right to left when the first letter of a known script is Hebrew or Arabic.
pub(crate) fn rtl(text: &str) -> bool {
    let right =
        |c| matches!(c, '\u{591}'..='\u{7ff}' | '\u{fb1d}'..='\u{fdfd}' | '\u{fe70}'..='\u{fefc}');
    text.chars()
        .find(|&c| {
            right(c)
                || c.is_ascii_alphabetic()
                || matches!(c, '\u{c0}'..='\u{24f}' | '\u{370}'..='\u{4ff}')
        })
        .is_some_and(right)
}
