use refdesk_core::{Item, Shape};
use refdesk_text::*;

fn note(text: &str, size: f64, width: Option<f64>) -> Item {
    let bounds = note_bounds([100., 200.], text, size, width, None);
    let shape = Shape::Note {
        text: text.into(),
        min_height: None,
    };
    Item::new(1, shape, bounds, "#ffe4a1", size)
}

#[test]
fn a_note_from_the_web_version_fits() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/web_measure.json")).unwrap();
    for case in cases.as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let size = case["size"].as_f64().unwrap();
        let web = [0, 1].map(|n| case["box"][n].as_f64().unwrap());
        let [_, _, w, h] = note_bounds([0., 0.], text, size, case["width"].as_f64(), None);
        // Never taller than the browser made it: that would spill out of its box.
        assert!(
            h <= web[1] + 1e-3,
            "{text:?}: height {h} here, {} on the web",
            web[1]
        );
        // Laid out in the web's box, the text still fits it.
        let l = layout(text, wrap_width(web[0], size));
        let needed = (f64::from(l.h) / 20. + 1.6) * size;
        assert!(
            needed <= web[1] + 1e-3,
            "{text:?}: needs {needed} of {}",
            web[1]
        );
        // Unlike the web version, a link may break after a slash, which saves a line.
        if !text.contains("http") {
            assert!(
                (w - web[0]).abs() < 0.02 * web[0],
                "{text:?}: width {w} here, {} on the web",
                web[0]
            );
            assert!(
                (h - web[1]).abs() < 1e-3,
                "{text:?}: height {h} here, {} on the web",
                web[1]
            );
        }
        eprintln!(
            "{w:8.2} {h:7.2} / web {:8.2} {:7.2}  {text:?}",
            web[0], web[1]
        );
    }
}

#[test]
fn arabic_letters_join_and_run_right_to_left() {
    let alone = layout("ب", 300.);
    let joined = layout("ببب", 300.);
    let isolated = &alone.lines[0].glyphs;
    let forms = &joined.lines[0].glyphs;
    // Initial, medial and final forms are three different glyphs, none the isolated one.
    let advance: f32 = forms.iter().map(|g| g.advance).sum();
    assert!(advance < 3. * isolated[0].advance, "letters did not join");
    let line = &joined.lines[0];
    assert!(line.rtl);
    // The first letter of the text is the rightmost one, against the right margin.
    assert!(joined.caret(0)[0] > joined.caret(2)[0]);
    assert!((joined.caret(0)[0] - 300.).abs() < 0.01);
    assert!((line.x + line.w - 300.).abs() < 0.01);
}

#[test]
fn directions_mix_within_a_line() {
    let text = "abc عربي نص def";
    let l = layout(text, 400.);
    assert_eq!(l.lines.len(), 1);
    assert!(!l.lines[0].rtl);
    let x = |word: &str| l.caret(text.find(word).unwrap())[0];
    // Latin reads left to right; the two Arabic words between swap places.
    assert!(x("abc") < x("نص"));
    assert!(x("نص") < x("عربي"));
    assert!(x("عربي") < x("def"));
    // A right-to-left line with Latin inside it.
    let text = "عربي abc نص";
    let l = layout(text, 400.);
    assert!(l.lines[0].rtl);
    let x = |word: &str| l.caret(text.find(word).unwrap())[0];
    assert!(x("نص") < x("abc"));
    assert!(x("abc") < x("عربي"));
    // Selecting a stretch that crosses the change of direction gives two boxes.
    let text = "ab عربي";
    let l = layout(text, 400.);
    let start = text.find('ع').unwrap();
    assert_eq!(l.selection(1..start + 2).len(), 2);
}

#[test]
fn formatting_becomes_marks_runs_and_sizes() {
    let l = layout(
        "# Title\n- dot\n- [ ] todo\n- [x] done **bold** https://a.io/x.",
        400.,
    );
    let [title, dot, todo, done] = &l.lines[..] else {
        panic!("{} lines", l.lines.len())
    };
    assert_eq!((title.size, title.h, title.mark), (30., 37.5, None));
    assert!(title.glyphs.iter().all(|g| g.bold));
    assert_eq!(title.glyphs.len(), 5);
    assert_eq!((dot.mark, dot.indent, dot.x), (Some(Mark::Dot), 18., 18.));
    assert_eq!((todo.mark, todo.indent), (Some(Mark::Todo), 28.));
    assert_eq!(done.mark, Some(Mark::Done));
    let link: Vec<_> = done.runs.iter().filter_map(|r| r.link.as_deref()).collect();
    assert_eq!(link, ["https://a.io/x"]);
    assert_eq!(done.runs.iter().filter(|r| r.bold).count(), 1);
    // Markers are hidden: "bold" shows four glyphs, without its stars.
    let bold = done.runs.iter().find(|r| r.bold).unwrap();
    assert_eq!(&l.text()[bold.source.clone()], "bold");
    // Heading rows, line gaps and the height the web version would give.
    assert_eq!(dot.y, 37.5 + 2.4);
    assert!((l.h - (37.5 + 3. * 25. + 3. * 2.4)).abs() < 1e-3);
}

#[test]
fn a_continued_line_has_no_mark_and_keeps_the_indent() {
    let l = layout("- [ ] one two three four five six seven", 120.);
    assert!(l.lines.len() > 1);
    assert!(l.lines[1..].iter().all(|l| l.mark.is_none() && l.x == 28.));
    assert!(l.lines.iter().all(|line| line.x + line.w <= l.width + 0.02));
}

#[test]
fn long_words_break_and_nothing_leaves_the_column() {
    let text = "a ".to_owned() + &"m".repeat(100);
    let l = layout(&text, 200.);
    assert_eq!(
        l.lines[0]
            .glyphs
            .iter()
            .filter(|g| g.source.start == 0)
            .count(),
        1
    );
    assert!(l.lines.len() > 5);
    assert!(l.lines.iter().all(|l| l.x + l.w <= 200.02));
    let shown: usize = l
        .lines
        .iter()
        .flat_map(|l| &l.glyphs)
        .filter(|g| g.source.start >= 2)
        .count();
    assert_eq!(shown, 100);
}

#[test]
fn height_grows_with_the_text() {
    let height = |t: &str| note_bounds([0., 0.], t, 20., Some(200.), None)[3];
    let mut last = 0.;
    for n in 1..6 {
        let h = height(&vec!["line"; n].join("\n"));
        assert!(h > last);
        last = h;
    }
    assert!(height(&"word ".repeat(40)) > height("word"));
    assert_eq!(
        note_bounds([3., 4.], "x", 20., Some(200.), Some(500.)),
        [3., 4., 200., 500.]
    );
    // One plain line: 25 units and 1.6 letters of padding.
    assert_eq!(height("x"), (25. / 20. + 1.6) * 20.);
}

#[test]
fn wrapping_is_the_same_at_every_size() {
    let text = "Layout happens at twenty units per letter, so the words stay where they are.\n- also لنص عربي";
    let lines = |size: f64| -> Vec<usize> {
        let item = note(text, size, Some(13.7 * size));
        note_layout(&item)
            .unwrap()
            .lines
            .iter()
            .map(|l| l.source.start)
            .collect()
    };
    let reference = lines(20.);
    for size in [0.3, 1., 7.77, 13., 99.9, 1234.5] {
        assert_eq!(lines(size), reference, "size {size}");
    }
    // And after scaling an item the way a resize does.
    let mut item = note(text, 20., Some(274.));
    for k in [1.1, 0.33, 7.3] {
        item.transform(5., 7., k);
        let starts: Vec<_> = note_layout(&item)
            .unwrap()
            .lines
            .iter()
            .map(|l| l.source.start)
            .collect();
        assert_eq!(starts, reference);
    }
}

#[test]
fn an_automatic_width_does_not_rewrap() {
    for text in [
        "hello wonderful world of references",
        "A deeper grip for\none-handed use?",
        "# عنوان طويل جدا للتجربة",
    ] {
        let item = note(text, 14., None);
        let wide = layout(text, wrap_width(17. * 14., 14.));
        assert!(
            note_layout(&item).unwrap().lines.len() <= wide.lines.len(),
            "{text}"
        );
    }
}

#[test]
fn cursor_positions_and_hits_agree() {
    let text = "# Head\nplain words that wrap onto more lines\n- **bold** end\nعربي نص";
    for l in [layout(text, 160.), source_layout(text, 160.)] {
        for (at, _) in text.char_indices() {
            let [x, y, _, h] = l.caret(at);
            let back = l.hit([x, y + h / 2.]);
            let again = l.caret(back);
            assert!(
                (again[0] - x).abs() < 0.01 && again[1] == y,
                "offset {at} became {back}: {:?} and {again:?}",
                [x, y]
            );
        }
        // Offsets past the end or inside a letter are moved, not a panic.
        assert_eq!(l.caret(text.len() + 9), l.caret(text.len()));
        let inside = text.find('ع').unwrap() + 1;
        assert_eq!(l.caret(inside), l.caret(inside - 1));
    }
}

#[test]
fn an_editor_sees_the_markup_and_moves_by_lines() {
    let text = "- one\n\nthree four ";
    let l = source_layout(text, 400.);
    assert_eq!(l.lines.len(), 3);
    assert!(l.lines.iter().all(|l| l.mark.is_none()));
    assert_eq!(l.lines[0].glyphs.len(), 5);
    // A space typed at the end moves the cursor.
    assert!(l.caret(text.len())[0] > l.caret(text.len() - 1)[0]);
    assert_eq!(l.move_line(2, true, None), 6);
    assert_eq!(l.move_line(6, true, Some(0.)), 7);
    assert_eq!(l.move_line(7, false, None), 6);
    assert_eq!(l.move_line(3, false, None), 0);
    assert_eq!(l.move_line(8, true, None), text.len());
    // The column is kept when going through a short line.
    let x = l.caret(3)[0];
    let through = l.move_line(l.move_line(3, true, Some(x)), true, Some(x));
    assert!((l.caret(through)[0] - x).abs() < 6.);
    let boxes = l.selection(2..12);
    assert_eq!(boxes.len(), 2);
    assert_eq!(boxes[0][1], 0.);
    assert_eq!(boxes[1][0], 0.);
    // A word split over two lines: a click at the end of the first stays there.
    let l = source_layout(&"x".repeat(60), 100.);
    let end = l.hit([1000., 5.]);
    assert_eq!(l.caret(end)[1], 0.);
}

#[test]
fn checkboxes_and_links_can_be_clicked() {
    let text = "- [ ] first\n- [x] second\nsee https://example.com here";
    let mut item = note(text, 30., None);
    let at = |item: &Item, x: f64, row: usize| {
        let l = note_layout(item).unwrap();
        let line = &l.lines[row];
        from_layout(item, [x, f64::from(line.y + line.h / 2.)])
    };
    for rot in [0., 37., 180.] {
        item.rot = rot;
        assert_eq!(note_at(&item, at(&item, 8., 0)), Some(NoteHit::Check(0)));
        assert_eq!(note_at(&item, at(&item, 8., 1)), Some(NoteHit::Check(1)));
        assert_eq!(note_at(&item, at(&item, 60., 0)), None);
        assert_eq!(
            note_at(&item, at(&item, 80., 2)),
            Some(NoteHit::Link("https://example.com".into()))
        );
        assert_eq!(note_at(&item, at(&item, 8., 2)), None);
    }
    assert_eq!(note_at(&item, [-500., -500.]), None);
    // Right to left: the box is on the right.
    let item = note("- [ ] مهمة", 30., Some(400.));
    let l = note_layout(&item).unwrap();
    let y = f64::from(l.lines[0].h / 2.);
    let right = from_layout(&item, [f64::from(l.width) - 8., y]);
    assert_eq!(note_at(&item, right), Some(NoteHit::Check(0)));
    assert_eq!(note_at(&item, from_layout(&item, [8., y])), None);

    assert_eq!(toggle_check(text, 0), text.replacen("[ ]", "[x]", 1));
    assert_eq!(toggle_check(text, 1), text.replacen("[x]", "[ ]", 1));
    assert_eq!(toggle_check(text, 2), text);
    assert_eq!(toggle_check(text, 9), text);
    assert_eq!(toggle_check("é [X] [ ]", 0), "é [ ] [ ]");
}

#[test]
fn ink_follows_the_web_formula() {
    for (paper, ink) in [
        ("#ffe4a1", "#201f22"),
        ("#383b40", "#ffffff"),
        ("#ffab83", "#201f22"),
        ("", "#ffffff"),
        ("#ff0000", "#ffffff"),
    ] {
        assert_eq!(note_ink(paper), ink, "{paper}");
    }
}

#[test]
fn hostile_text_never_panics() {
    let parts = [
        "a", " ", "\n", "\r", "\t", "**", "*", "#", "- ", "[x]", "[", "]", "http://", "https://",
        ".", "\u{2029}", "\u{85}", "\u{1c}", "\u{200f}", "\u{200d}", "\u{301}", "ع", "ـ",
        "\u{64e}", "لا", "é", "\u{feff}", "\0", "\u{202e}", "\u{2066}", "fi", "-", "/", "1",
    ];
    let mut seed = 0x2545f4914f6cdd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for round in 0..1500 {
        let text: String = (0..next() % 40)
            .map(|_| parts[next() % parts.len()])
            .collect();
        let width = [30., 61.5, 300., 1e6][round % 4];
        for l in [layout(&text, width), source_layout(&text, width)] {
            assert!(l.h >= 25. && l.w.is_finite());
            for at in 0..=text.len() {
                let [x, y, ..] = l.caret(at);
                assert!(x.is_finite() && y.is_finite());
                l.move_line(at, round % 2 == 0, None);
            }
            l.selection(0..text.len());
            l.hit([17., 40.]);
        }
        toggle_check(&text, next() % 5);
    }
    for text in ["x".repeat(8192), "ا".repeat(4096), "\n".repeat(8192)] {
        assert!(!layout(&text, 30.).lines.is_empty());
    }
}

#[test]
fn scripts_the_bundled_fonts_lack_use_the_system() {
    assert!(!needs_system_fonts(
        "Hello, «world» — عربي ١٢٣ → €\n\u{200f}"
    ));
    for text in ["日本語", "한글", "👍", "עברית"] {
        assert!(needs_system_fonts(text), "{text}");
        // Whatever fonts this computer has, layout works.
        assert_eq!(layout(text, 300.).lines.len(), 1);
    }
    assert!(system_fonts_ready());
    // Loading them does not change text the bundled fonts can set.
    preload_system_fonts();
    assert_eq!(note_bounds([0., 0.], "unchanged", 20., None, None)[2], {
        let l = layout("unchanged", 300.);
        (f64::from(l.w) * 1.05 / 20. + 2.02).max(5.) * 20.
    });
}

#[test]
fn layouts_can_cross_threads_and_are_cached() {
    let a = layout("cached", 200.);
    let b = std::thread::spawn(|| layout("cached", 200.))
        .join()
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    assert!(!std::sync::Arc::ptr_eq(&a, &layout("cached", 201.)));
    assert!(!std::sync::Arc::ptr_eq(&a, &source_layout("cached", 200.)));
}
