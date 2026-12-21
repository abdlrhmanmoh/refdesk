//! Native controls live outside the canvas, so drawing, picking and board_view
//! all use the same unobstructed viewport. Keyboard and buttons share dispatch.
use super::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    pango,
};

pub const COLORS: [&str; 6] = [CORAL, "#ffe4a1", "#8ae0b4", "#89bfff", "#c9a4ff", "#f5f5f3"];
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Pan,
    Pen,
    Arrow,
    BoxTool,
    Note,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Pick(Tool),
    Undo,
    Redo,
    Import,
    Export,
    Zoom(f64),
    Actual,
    Fit,
    Grid,
    Color(usize),
    Size,
    Help,
    New,
    Open,
    SaveAs,
    Save,
    Folder,
}

fn separator() -> gtk::Separator {
    gtk::Separator::builder()
        .orientation(Vertical)
        .valign(Align::Center)
        .height_request(18)
        .build()
}
fn identify(w: &impl IsA<gtk::Widget>, tip: &str) {
    let tip = &platform::keys(tip);
    w.set_tooltip_text(Some(tip));
    w.as_ref()
        .update_property(&[gtk::accessible::Property::Label(tip)]);
}
fn button(area: &gtk::DrawingArea, state: &Shared, a: Action, tip: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .focus_on_click(false)
        .valign(Align::Center)
        .build();
    b.add_css_class("rd-button");
    identify(&b, tip);
    if !matches!(a, Actual | Size | Import) {
        b.set_child(Some(&icons::glyph(a)));
    }
    let weak = area.downgrade();
    let st = state.clone();
    b.connect_clicked(move |b| {
        if let Some(pop) = b
            .ancestor(gtk::Popover::static_type())
            .and_downcast::<gtk::Popover>()
        {
            pop.popdown();
        }
        if let Some(area) = weak.upgrade() {
            if st.borrow().drag.is_some() || !notes::finish(&area, &st, false) {
                return;
            }
            area.grab_focus();
            dispatch(&area, &st, a);
        }
    });
    b
}
fn row(name: &str, keys: &str) -> gtk::Box {
    let r = gtk::Box::new(Horizontal, 32);
    let left = gtk::Label::builder()
        .label(name)
        .xalign(0.)
        .hexpand(true)
        .build();
    let right = gtk::Label::new(Some(&platform::keys(keys)));
    right.add_css_class("keys");
    r.append(&left);
    r.append(&right);
    r
}
/// Return keyboard input to an open note, or to the canvas.
fn refocus(area: &gtk::DrawingArea, state: &Shared) {
    let input = state.borrow().editing.as_ref().map(|e| e.input());
    match input {
        Some(input) => input.grab_focus(),
        None => area.grab_focus(),
    };
}
/// Tab navigation can land on a toolbar; Esc always leads back out of it.
fn escape(bar: &impl IsA<gtk::Widget>, area: &gtk::DrawingArea, state: &Shared) {
    let keys = gtk::EventControllerKey::new();
    let weak = area.downgrade();
    let st = Rc::downgrade(state);
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let (Some(area), Some(st)) = (weak.upgrade(), st.upgrade()) {
            refocus(&area, &st);
        }
        glib::Propagation::Stop
    });
    bar.as_ref().add_controller(keys);
}
fn menu(area: &gtk::DrawingArea, state: &Shared, content: &gtk::Box, tip: &str) -> gtk::MenuButton {
    let pop = gtk::Popover::builder()
        .child(content)
        .has_arrow(false)
        .build();
    pop.add_css_class("rd-popover");
    // GTK returns focus to the menu button after `closed`, which would swallow
    // canvas shortcuts, so hand it back once that has finished.
    let weak = area.downgrade();
    let st = Rc::downgrade(state);
    pop.connect_closed(move |_| {
        let (weak, st) = (weak.clone(), st.clone());
        glib::idle_add_local_once(move || {
            if let (Some(area), Some(st)) = (weak.upgrade(), st.upgrade()) {
                refocus(&area, &st);
            }
        });
    });
    let menu = gtk::MenuButton::builder()
        .popover(&pop)
        .valign(Align::Center)
        .build();
    identify(&menu, tip);
    menu.add_css_class("rd-menu");
    menu
}
fn project_menu(area: &gtk::DrawingArea, state: &Shared, title: &gtk::Label) -> gtk::MenuButton {
    let list = gtk::Box::new(Vertical, 1);
    for (a, name, keys) in [
        (New, "New board…", "Ctrl Shift N"),
        (Open, "Open board…", "Ctrl Shift O"),
        (Save, "Save", "Ctrl S"),
        (SaveAs, "Save as…", "Ctrl Shift S"),
        (Import, "Add images…", "Ctrl O"),
        (Folder, "Import folder…", "Ctrl I"),
        (Export, "Export PNG…", "Ctrl E"),
        (Undo, "Undo", "Ctrl Z"),
        (Redo, "Redo", "Ctrl Shift Z"),
    ] {
        if matches!(a, Import | Undo) {
            list.append(&gtk::Separator::new(Horizontal));
        }
        let b = button(area, state, a, name);
        b.set_child(Some(&row(name, keys)));
        b.set_tooltip_text(None);
        list.append(&b);
    }
    let file = menu(area, state, &list, "Board menu");
    let name = gtk::Box::new(Horizontal, 8);
    let bytes = glib::Bytes::from_static(include_bytes!("../../assets/io.refdesk.Refdesk.svg"));
    let logo = match gdk::Texture::from_bytes(&bytes) {
        Ok(texture) => gtk::Image::from_paintable(Some(&texture)),
        Err(_) => gtk::Image::from_icon_name("open-menu-symbolic"),
    };
    logo.set_pixel_size(27);
    name.append(&logo);
    name.append(title);
    name.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
    file.set_child(Some(&name));
    file
}
fn shortcuts(area: &gtk::DrawingArea, state: &Shared) -> gtk::MenuButton {
    let list = gtk::Box::new(Vertical, 8);
    list.add_css_class("guide");
    for (name, keys) in [
        ("Select / pan", "V / H"),
        ("Pencil / arrow / rectangle / note", "P / A / R / N"),
        ("Pan / zoom", "Space + drag / wheel"),
        ("Frame all / selection", "F / Shift F"),
        ("Actual zoom / toggle grid", "1 / G"),
        ("Edit note / frame image", "Double-click"),
        ("Finish note", "Ctrl Enter or click out"),
        ("Rotate / mirror image", "T / M"),
        ("Send back / bring front", "[ / ]"),
        ("Paste image", "Ctrl V"),
        ("Hide controls / cancel", "Tab / Esc"),
    ] {
        list.append(&row(name, keys));
    }
    let help = menu(area, state, &list, "Keyboard shortcuts   ?");
    help.set_child(Some(&icons::glyph(Help)));
    help
}

pub struct Controls {
    header: gtk::HeaderBar,
    footer: gtk::Box,
    title: gtk::Label,
    history: gtk::Box,
    undo: gtk::Button,
    redo: gtk::Button,
    add_label: gtk::Label,
    export: gtk::Button,
    tools: Vec<(Tool, gtk::Button)>,
    palette: gtk::Box,
    swatches: Vec<gtk::Button>,
    size: gtk::Button,
    status: gtk::Label,
    grid: gtk::Button,
    zoom: gtk::Button,
    pub help: gtk::MenuButton,
    last: Option<DisplayState>,
}
// Only refresh GTK properties when the corresponding workspace state changes.
#[derive(PartialEq)]
struct DisplayState {
    path: PathBuf,
    revision: u64,
    selected: Option<u64>,
    width: i32,
    zoom: f64,
    tool: Tool,
    color: usize,
    weight: f64,
    grid: bool,
    hidden: bool,
    editing: bool,
}
impl Controls {
    pub fn attach(win: &impl IsA<gtk::Window>, area: &gtk::DrawingArea, state: &Shared) -> Self {
        win.as_ref().add_css_class("rd-window");
        let style = gtk::CssProvider::new();
        style.load_from_data(include_str!("controls.css"));
        gtk::style_context_add_provider_for_display(
            &area.display(),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let make = |a, tip| button(area, state, a, tip);
        let header = gtk::HeaderBar::new();
        header.add_css_class("rd-header");
        let title = gtk::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(20)
            .build();
        header.pack_start(&project_menu(area, state, &title));
        let history = gtk::Box::new(Horizontal, 1);
        let undo = make(Undo, "Undo   Ctrl Z");
        let redo = make(Redo, "Redo   Ctrl Shift Z");
        history.append(&separator());
        history.append(&undo);
        history.append(&redo);
        header.pack_start(&history);
        let strip = gtk::Box::new(Horizontal, 2);
        let mut tools = Vec::new();
        use Tool::*;
        for (t, tip) in [
            (Select, "Select   V"),
            (Pan, "Pan   H"),
            (Pen, "Pencil   P"),
            (Arrow, "Arrow   A"),
            (BoxTool, "Rectangle   R"),
            (Note, "Note   N"),
        ] {
            if t == Pen {
                strip.append(&separator());
            }
            let b = make(Pick(t), tip);
            strip.append(&b);
            tools.push((t, b));
        }
        header.set_title_widget(Some(&strip));
        let export = make(Export, "Export PNG   Ctrl E");
        header.pack_end(&export);
        let import = make(Import, "Add images   Ctrl O");
        let add = gtk::Box::new(Horizontal, 3);
        let add_label = gtk::Label::new(Some("Add images"));
        add.append(&icons::glyph(Import));
        add.append(&add_label);
        import.set_child(Some(&add));
        import.add_css_class("add-images");
        header.pack_end(&import);
        win.set_titlebar(Some(&header));

        let body = gtk::Box::new(Vertical, 0);
        let overlay = notes::overlay(area, state);
        overlay.set_vexpand(true);
        body.append(&overlay);
        let footer = gtk::Box::new(Horizontal, 2);
        footer.add_css_class("rd-footer");
        let palette = gtk::Box::new(Horizontal, 1);
        let mut swatches = vec![];
        for (i, name) in ["Coral", "Sand", "Mint", "Blue", "Lilac", "White"]
            .into_iter()
            .enumerate()
        {
            let b = make(Color(i), name);
            palette.append(&b);
            swatches.push(b);
        }
        let size = make(Size, "Cycle size");
        palette.append(&size);
        footer.append(&palette);
        let status = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .single_line_mode(true)
            .build();
        footer.append(&status);
        let grid = make(Grid, "Toggle grid   G");
        let zoom = make(Actual, "Reset zoom to 100%   1");
        zoom.add_css_class("zoom");
        let help = shortcuts(area, state);
        footer.append(&grid);
        footer.append(&separator());
        footer.append(&make(Zoom(-1.), "Zoom out   −"));
        footer.append(&zoom);
        footer.append(&make(Zoom(1.), "Zoom in   +"));
        footer.append(&make(Fit, "Frame all   F"));
        footer.append(&separator());
        footer.append(&help);
        body.append(&footer);
        escape(&header, area, state);
        escape(&footer, area, state);
        win.set_child(Some(&body));
        let mut controls = Self {
            header,
            footer,
            title,
            history,
            undo,
            redo,
            add_label,
            export,
            tools,
            palette,
            swatches,
            size,
            status,
            grid,
            zoom,
            help,
            last: None,
        };
        controls.sync(&state.borrow());
        controls
    }
    pub fn sync(&mut self, u: &Workspace) {
        let b = &u.board;
        let width = b.screen[0] as i32;
        let next = DisplayState {
            path: b.root.clone(),
            revision: b.doc.revision,
            selected: b.selected,
            width,
            zoom: b.doc.view.zoom,
            tool: u.tool,
            color: u.color,
            weight: u.weight,
            grid: u.grid,
            hidden: u.hidden,
            editing: u.editing.is_some(),
        };
        if self.last.as_ref() == Some(&next) {
            return;
        }
        self.last = Some(next);
        self.header.set_visible(!u.hidden);
        self.footer.set_visible(!u.hidden);
        let file = b.root.file_name().unwrap_or_default().to_string_lossy();
        self.title
            .set_text(file.strip_suffix(".refdesk").unwrap_or(&file));
        if width < 750 {
            self.header.add_css_class("compact");
        } else {
            self.header.remove_css_class("compact");
        }
        self.title.set_visible(width >= 650);
        self.history.set_visible(width >= 750);
        self.export.set_visible(width >= 620);
        self.add_label.set_visible(width >= 850);
        self.undo.set_sensitive(!b.undo.is_empty());
        self.redo.set_sensitive(!b.redo.is_empty());
        let choose = |b: &gtk::Button, active: bool| {
            if b.has_css_class("chosen") == active {
                return;
            }
            if active {
                b.add_css_class("chosen");
            } else {
                b.remove_css_class("chosen");
            }
            b.update_state(&[gtk::accessible::State::Pressed(if active {
                gtk::AccessibleTristate::True
            } else {
                gtk::AccessibleTristate::False
            })]);
            if let Some(child) = b.child() {
                child.queue_draw();
            }
        };
        for (t, b) in &self.tools {
            choose(b, *t == u.tool);
        }
        for (i, b) in self.swatches.iter().enumerate() {
            choose(b, i == u.color);
        }
        choose(&self.grid, u.grid);
        let drawing = !matches!(u.tool, Tool::Select | Tool::Pan);
        self.palette.set_visible(drawing);
        self.status.set_visible(!drawing || width > 540);
        self.size.set_label(&format!("{} px", u.size()));
        self.size.set_visible(drawing);
        let z = b.doc.view.zoom * 100.;
        self.zoom.set_label(&if z < 1. {
            format!("{z:.1}%")
        } else {
            format!("{z:.0}%")
        });
        let n = b.doc.items.len();
        let status = if u.editing.is_some() {
            platform::keys("Ctrl Enter to finish    /    Esc to cancel")
        } else if drawing {
            String::new()
        } else if let Some(Shape::Image {
            name,
            source,
            pixels,
            ..
        }) = b
            .selected
            .and_then(|id| b.index(id).ok())
            .map(|i| &b.doc.items[i].shape)
        {
            let path = source.as_ref().unwrap_or(name);
            match pixels {
                Some([x, y]) => format!("{path}    /    {x} × {y} px"),
                None => path.clone(),
            }
        } else if n == 0 {
            "Space + drag to pan    /    Scroll to zoom".into()
        } else {
            format!("{n} {}", if n == 1 { "item" } else { "items" })
        };
        self.status.set_text(&status);
    }
}
