//! PureRef notes are plain text or the HTML that Qt writes. This takes the text
//! out of it in one pass, without an HTML engine.

/// Longest note, in UTF-16 units as the web version counts them. At most three
/// bytes each, so it fits the 8192 bytes a Refdesk note may have.
const MAX_UNITS: usize = 2700;

/// The text of a note, or an empty string if it has none.
pub(crate) fn plain(source: &str) -> String {
    let text = if is_html(source) {
        collapse(&strip(&break_lines(source)))
    } else {
        source.into()
    };
    // NUL goes first, so that what is trimmed cannot come back to the front.
    let text = text.replace('\0', "");
    let mut units = 0;
    text.trim_matches(space)
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= MAX_UNITS
        })
        .collect()
}

/// What JavaScript's `trim` removes, and what `Item::valid` counts as blank.
fn space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Is there a `<` followed by a letter, closed somewhere later?
fn is_html(s: &str) -> bool {
    let b = s.as_bytes();
    b.windows(2)
        .position(|w| w[0] == b'<' && w[1].is_ascii_alphabetic())
        .is_some_and(|at| b[at + 2..].contains(&b'>'))
}

/// A new line after every line break, paragraph, list item and block, and the
/// same line endings everywhere.
fn break_lines(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    let (mut done, mut at) = (0, 0);
    while let Some(open) = memchr::memchr(b'<', &b[at..]).map(|i| at + i) {
        at = open + 1;
        let breaks = [&b"br"[..], b"/p", b"/li", b"/div"].iter().any(|tag| {
            b.get(at..at + tag.len())
                .is_some_and(|t| t.eq_ignore_ascii_case(tag))
        });
        if breaks {
            let Some(end) = memchr::memchr(b'>', &b[at..]).map(|i| at + i + 1) else {
                break;
            };
            out.push_str(&s[done..end]);
            out.push('\n');
            (done, at) = (end, end);
        }
    }
    out.push_str(&s[done..]);
    out.replace("\r\n", "\n").replace('\r', "\n")
}

/// The text between tags, leaving out comments, styles, scripts and the title.
fn strip(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while let Some(open) = memchr::memchr(b'<', &b[at..]).map(|i| at + i) {
        decode(&s[at..open], &mut out);
        at = open + 1;
        let next = b.get(at).copied().unwrap_or(0);
        if b[at..].starts_with(b"!--") {
            // `<!-->` is already a whole comment.
            at = memchr::memmem::find(&b[at + 1..], b"-->").map_or(b.len(), |i| at + 1 + i + 3);
        } else if next == b'!' || next == b'?' {
            at = after_close(b, at);
        } else if next == b'/' {
            at = match b.get(at + 1) {
                Some(c) if c.is_ascii_alphabetic() => after_tag(b, at + 1),
                Some(_) => after_close(b, at),
                None => {
                    out.push_str("</");
                    b.len()
                }
            };
        } else if next.is_ascii_alphabetic() {
            let name = &b[at..];
            let name = &name[..name
                .iter()
                .position(|&c| c.is_ascii_whitespace() || c == b'/' || c == b'>')
                .unwrap_or(name.len())];
            at = after_tag(b, at);
            let hidden = [&b"style"[..], b"script", b"title"]
                .into_iter()
                .find(|t| name.eq_ignore_ascii_case(t));
            if let Some(tag) = hidden {
                at = after_end_tag(b, at, tag);
            }
        } else {
            out.push('<');
        }
    }
    decode(&s[at..], &mut out);
    out
}

fn after_close(b: &[u8], at: usize) -> usize {
    memchr::memchr(b'>', &b[at..]).map_or(b.len(), |i| at + i + 1)
}

/// Past the `>` that ends the tag whose name starts at `at`; a `>` inside a
/// quoted attribute value does not count.
fn after_tag(b: &[u8], mut at: usize) -> usize {
    let mut value = false;
    while let Some(&c) = b.get(at) {
        at += 1;
        match c {
            b'>' => return at,
            b'=' => value = true,
            b'"' | b'\'' if value => {
                at = memchr::memchr(c, &b[at..]).map_or(b.len(), |i| at + i + 1);
                value = false;
            }
            c if !c.is_ascii_whitespace() => value = false,
            _ => {}
        }
    }
    at
}

fn after_end_tag(b: &[u8], mut at: usize, tag: &[u8]) -> usize {
    while let Some(open) = memchr::memmem::find(&b[at..], b"</").map(|i| at + i) {
        at = open + 2;
        if b.get(at..at + tag.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(tag))
        {
            return after_tag(b, at);
        }
    }
    b.len()
}

/// Append text with its character references replaced.
fn decode(mut s: &str, out: &mut String) {
    while let Some(at) = s.find('&') {
        out.push_str(&s[..at]);
        s = &s[at + 1..];
        match reference(s) {
            Some((c, used)) => {
                out.push(c);
                s = &s[used..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(s);
}

/// The character named after an `&`, and how many bytes of `s` it took.
fn reference(s: &str) -> Option<(char, usize)> {
    let b = s.as_bytes();
    let semicolon = |n: usize| n + usize::from(b.get(n) == Some(&b';'));
    if b.first() == Some(&b'#') {
        let hex = matches!(b.get(1), Some(b'x' | b'X'));
        let (start, radix) = if hex { (2, 16) } else { (1, 10) };
        let mut end = start;
        let mut value = 0u32;
        while let Some(d) = b.get(end).and_then(|&c| char::from(c).to_digit(radix)) {
            value = value.saturating_mul(radix).saturating_add(d);
            end += 1;
        }
        let c = char::from_u32(value).filter(|&c| c != '\0');
        return (end > start).then(|| (c.unwrap_or('\u{fffd}'), semicolon(end)));
    }
    // The few that work without a semicolon.
    for (name, c) in [
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
        ("nbsp", '\u{a0}'),
    ] {
        if s.starts_with(name) {
            return Some((c, semicolon(name.len())));
        }
    }
    [
        ("apos;", '\''),
        ("copy;", '©'),
        ("reg;", '®'),
        ("deg;", '°'),
        ("times;", '×'),
        ("middot;", '·'),
        ("bull;", '•'),
        ("hellip;", '…'),
        ("ndash;", '–'),
        ("mdash;", '—'),
        ("lsquo;", '‘'),
        ("rsquo;", '’'),
        ("ldquo;", '“'),
        ("rdquo;", '”'),
        ("euro;", '€'),
        ("trade;", '™'),
    ]
    .iter()
    .find(|(name, _)| s.starts_with(name))
    .map(|&(name, c)| (c, name.len()))
}

/// No more than one empty line in a row.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut lines = 0;
    for c in s.chars() {
        lines = if c == '\n' { lines + 1 } else { 0 };
        if lines <= 2 {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_html_keeps_paragraphs_apart() {
        let html = "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.0//EN\">\n<html><head>\
<meta name=\"qrichtext\" content=\"1\" /><style type=\"text/css\">\np { x: 1 }\n</style></head>\
<body style=\" font-family:'A > B';\">\n<p>one &amp; &lt;two&gt;</p>\n<p><br /></p>\n\
<p><span style=\"x\">three</span>&#x41;&nbsp;</p></body></html>";
        assert_eq!(plain(html), "one & <two>\n\nthreeA");
    }

    #[test]
    fn text_that_is_not_html_is_only_trimmed() {
        assert_eq!(
            plain("  a &amp; b < c\n\n\n\nd > e "),
            "a &amp; b < c\n\n\n\nd > e"
        );
        assert_eq!(plain("<b"), "<b");
        assert_eq!(plain(&format!("\0{}a", " ".repeat(3000))), "a");
    }

    #[test]
    fn long_text_fits_a_note() {
        let long = "€".repeat(5000);
        assert_eq!(plain(&long).len(), 8100);
        let pairs = format!("a{}", "😀".repeat(2000));
        assert_eq!(plain(&pairs).encode_utf16().count(), 2699);
    }

    #[test]
    fn broken_html_ends_quietly() {
        for s in [
            "<a x='",
            "<p>a<!-- b",
            "<p>a</",
            "<p>&#999999999999;",
            "<style>x<a>",
            "<a>&",
        ] {
            plain(s);
        }
    }
}
