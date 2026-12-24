//! PDFs written by hand, for the tests of the program and of its window.

/// A page of 200 by 300 points.
pub struct Page {
    /// What its dictionary has besides the usual.
    pub entries: String,
    /// The filters that `drawing` went through.
    pub filters: String,
    pub drawing: Vec<u8>,
}

/// The lower half is as red as its number. Above it is a word in a font that the
/// PDF does not bring along.
pub fn page(number: usize) -> Page {
    let red = number as f64 / 255.;
    Page {
        entries: String::new(),
        filters: String::new(),
        drawing: format!(
            "{red} 0 0 rg 0 0 200 150 re f BT 0 0 1 rg /F 40 Tf 20 200 Td (Hand) Tj ET"
        )
        .into(),
    }
}

/// A page that draws a form which draws another one twice, and so on, for longer
/// than anybody lives.
#[allow(dead_code)] // Not in every program that has this module.
pub fn endless() -> Page {
    Page {
        drawing: b"/X0 Do".to_vec(),
        ..page(0)
    }
}

/// A page of a few bytes that become terabytes.
pub fn bomb() -> Page {
    const TIMES: usize = 5;
    let mut end = vec![128];
    for _ in 1..TIMES {
        end.insert(0, end.len() as u8 - 1);
        end.push(128);
    }
    Page {
        filters: "/RunLengthDecode".repeat(TIMES),
        drawing: [vec![129; 1000], end].concat(),
        ..page(0)
    }
}

/// `trailer` is what the trailer has besides the usual.
pub fn file(pages: &[Page], trailer: &str) -> Vec<u8> {
    const FORMS: usize = 45;
    let stream = |entries: &str, data: &[u8]| {
        let head = format!("<<{entries}/Length {}>>stream\n", data.len());
        [head.as_bytes(), data, b"\nendstream"].concat()
    };
    let first = 3 + FORMS;
    let kids: String = (0..pages.len())
        .map(|n| format!("{} 0 R ", first + 2 * n))
        .collect();
    let forms: String = (0..FORMS).map(|n| format!("/X{n} {} 0 R", 3 + n)).collect();
    let mut objects = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        format!(
            "<</Type/Pages/Count {}/Kids[{kids}]/MediaBox[0 0 200 300]/Resources<<\
             /Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>/XObject<<{forms}>>>>>>",
            pages.len()
        )
        .into(),
    ];
    for n in 1..=FORMS {
        let next = format!("/X{n} Do ").repeat(2);
        let entries = format!(
            "/Type/XObject/Subtype/Form/BBox[0 0 200 300]/Resources<</XObject<<{forms}>>>>"
        );
        objects.push(stream(&entries, next.as_bytes()));
    }
    for (n, page) in pages.iter().enumerate() {
        let drawing = first + 2 * n + 1;
        let entries = format!(
            "<</Type/Page/Parent 2 0 R/Contents {drawing} 0 R{}>>",
            page.entries
        );
        objects.push(entries.into());
        let filters = format!("/Filter[{}]", page.filters);
        objects.push(stream(&filters, &page.drawing));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut table = String::from("0000000000 65535 f \n");
    for (n, object) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n", n + 1).bytes());
        out.extend(object);
        out.extend(b"\nendobj\n");
    }
    let (count, start) = (objects.len() + 1, out.len());
    let end = format!(
        "xref\n0 {count}\n{table}trailer\n<</Size {count}/Root 1 0 R{trailer}>>\n\
         startxref\n{start}\n%%EOF\n"
    );
    out.extend(end.bytes());
    out
}

pub fn pages(count: usize) -> Vec<u8> {
    file(&(1..=count).map(page).collect::<Vec<_>>(), "")
}

/// Opens only with a password.
pub fn locked() -> Vec<u8> {
    let keys = "00".repeat(32);
    let trailer =
        format!("/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{keys}>/U<{keys}>>>");
    file(&[page(1)], &trailer)
}
