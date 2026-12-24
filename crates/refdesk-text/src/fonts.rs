//! The bundled fonts, and the system's for the scripts they lack.
use cosmic_text::{Fallback, FontSystem, PlatformFallback, fontdb};
use std::sync::{Arc, LazyLock, Mutex, Once, OnceLock};
use swash::FontRef;

pub(crate) const SANS: &str = "IBM Plex Sans";
pub(crate) const ARABIC: &str = "IBM Plex Sans Arabic";

/// Sans first, then Arabic; regular before semibold. Static, as a constant would be
/// in the program once more for each use.
static FILES: [&[u8]; 4] = [
    include_bytes!("../fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../fonts/IBMPlexSansArabic-Regular.ttf"),
    include_bytes!("../fonts/IBMPlexSansArabic-SemiBold.ttf"),
];

/// The regular fonts by name, for the controls of a window to be written in.
pub static CONTROLS: [(&str, &[u8]); 2] = [(SANS, FILES[0]), (ARABIC, FILES[2])];

/// Text that the bundled fonts cover never looks at system fonts, so it is the
/// same on every computer and nothing is scanned for it.
static BUNDLED: LazyLock<Mutex<FontSystem>> = LazyLock::new(|| Mutex::new(load(false)));
static SYSTEM: OnceLock<Mutex<FontSystem>> = OnceLock::new();

pub(crate) fn engine(text: &str) -> &'static Mutex<FontSystem> {
    if needs_system_fonts(text) {
        system()
    } else {
        &BUNDLED
    }
}

fn system() -> &'static Mutex<FontSystem> {
    SYSTEM.get_or_init(|| Mutex::new(load(true)))
}

/// Whether `text` has letters that only a system font can show, such as CJK or
/// emoji. The first layout of such text scans the system's fonts.
pub fn needs_system_fonts(text: &str) -> bool {
    static MAPS: LazyLock<[FontRef<'static>; 2]> =
        LazyLock::new(|| [0, 2].map(|n| FontRef::from_index(FILES[n], 0).expect("bundled font")));
    text.chars().any(|c| {
        let unseen = c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e01ef}');
        !unseen && !MAPS.iter().any(|f| f.charmap().map(c) != 0)
    })
}

pub fn system_fonts_ready() -> bool {
    SYSTEM.get().is_some()
}

/// Scan system fonts on another thread, so that the window never waits for it.
pub fn preload_system_fonts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Where there are no threads, as on the web, they load when a text first
        // needs them.
        let _ = std::thread::Builder::new().spawn(|| {
            system();
        });
    });
}

struct Fallbacks(PlatformFallback);
impl Fallback for Fallbacks {
    fn common_fallback(&self) -> &[&'static str] {
        self.0.common_fallback()
    }
    fn forbidden_fallback(&self) -> &[&'static str] {
        self.0.forbidden_fallback()
    }
    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
        if script == unicode_script::Script::Arabic {
            &[ARABIC]
        } else {
            self.0.script_fallback(script, locale)
        }
    }
}

fn load(system: bool) -> FontSystem {
    let mut db = fontdb::Database::new();
    for file in FILES {
        db.load_font_source(fontdb::Source::Binary(Arc::new(file)));
    }
    if system {
        let ours: Vec<_> = db.faces().map(|f| f.id).collect();
        db.load_system_fonts();
        // An installed Plex of another version must not replace the bundled one.
        let other: Vec<_> = db
            .faces()
            .filter(|f| !ours.contains(&f.id))
            .filter(|f| f.families.iter().any(|(n, _)| n == SANS || n == ARABIC))
            .map(|f| f.id)
            .collect();
        for id in other {
            db.remove_face(id);
        }
    }
    FontSystem::new_with_locale_and_db_and_fallback(locale(), db, Fallbacks(PlatformFallback))
}

/// Chinese, Japanese and Korean share code points; the language picks the font.
fn locale() -> String {
    let var = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    let tag = var.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    match tag.split('-').next() {
        Some(lang @ ("ja" | "ko")) => lang.into(),
        Some("zh") => tag,
        _ => "en-US".into(),
    }
}
