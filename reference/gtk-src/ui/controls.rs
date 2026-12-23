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
    Eraser,
    Picker,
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
    Gray,
    Gpu,
    Crop,
    SelectAll,
    Duplicate,
    Arrange(How),
    Rotate,
    Mirror,
    Front,
    Back,
    Delete,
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
fn canvas_button(
    area: &gtk::DrawingArea,
    state: &Shared,
    activate: impl Fn(&gtk::DrawingArea, &Shared) + 'static,
) -> gtk::Button {
    let b = gtk::Button::builder()
        .focus_on_click(false)
        .valign(Align::Center)
        .build();
    b.add_css_class("rd-button");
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
            activate(&area, &st);
        }
    });
    b
}
fn button(area: &gtk::DrawingArea, state: &Shared, a: Action, tip: &str) -> gtk::Button {
    let b = canvas_button(area, state, move |area, state| dispatch(area, state, a));
    identify(&b, tip);
    if !matches!(a, Actual | Size | Import | Gpu) {
        b.set_child(Some(&icons::glyph(a)));
    }
    b
}
// Only an accepted dialog writes the workspace. Updating the swatch in sync
// never emits a color-change notification while the workspace is borrowed.
fn choose_color(area: &gtk::DrawingArea, state: &Shared) {
    let parent = area.root().and_downcast::<gtk::Window>();
    let initial = gdk::RGBA::parse(&state.borrow().color).ok();
    let dialog = gtk::ColorDialog::builder()
        .title("Choose ink color")
        .with_alpha(false)
        .modal(true)
        .build();
    let state = state.clone();
    let area = area.clone();
    dialog.choose_rgba(
        parent.as_ref(),
        initial.as_ref(),
        gio::Cancellable::NONE,
        move |result| {
            if let Ok(rgb) = result {
                let [r, g, b] = [rgb.red(), rgb.green(), rgb.blue()]
                    .map(|channel| (channel * 255.).round() as u8);
                state.borrow_mut().color = format!("#{r:02x}{g:02x}{b:02x}");
                area.queue_draw();
            }
        },
    );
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
fn popover(area: &gtk::DrawingArea, state: &Shared, content: &gtk::Box) -> gtk::Popover {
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
    pop
}
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    Any,
    Image,
    OneImage,
    Several,
}
/// Everything that can be done to the selection. Used by the footer button and
/// by right-clicking the canvas, and only lists what applies.
#[derive(Clone)]
struct ItemMenu {
    pop: gtk::Popover,
    parts: Rc<Vec<(gtk::Widget, Needs)>>,
}
impl ItemMenu {
    fn new(area: &gtk::DrawingArea, state: &Shared) -> Self {
        let list = gtk::Box::new(Vertical, 1);
        let mut parts: Vec<(gtk::Widget, Needs)> = vec![];
        let strip = gtk::Box::new(Horizontal, 1);
        for (how, tip) in [
            (How::Left, "Align left"),
            (How::CenterX, "Align centers"),
            (How::Right, "Align right"),
            (How::SpreadX, "Space evenly across"),
            (How::Top, "Align top"),
            (How::CenterY, "Align middles"),
            (How::Bottom, "Align bottom"),
            (How::SpreadY, "Space evenly down"),
        ] {
            strip.append(&button(area, state, Arrange(how), tip));
        }
        list.append(&strip);
        parts.push((strip.upcast(), Needs::Several));
        for (a, name, keys, needs) in [
            (
                Arrange(How::Tidy),
                "Tidy into rows",
                "Ctrl P",
                Needs::Several,
            ),
            (Arrange(How::SameWidth), "Match widths", "", Needs::Several),
            (
                Arrange(How::SameHeight),
                "Match heights",
                "",
                Needs::Several,
            ),
            (Crop, "Crop", "C", Needs::OneImage),
            (Rotate, "Rotate", "T", Needs::Image),
            (Mirror, "Mirror", "M", Needs::Image),
            (Duplicate, "Duplicate", "Ctrl D", Needs::Any),
            (Front, "Bring to front", "]", Needs::Any),
            (Back, "Send to back", "[", Needs::Any),
            (Delete, "Delete", "Del", Needs::Any),
        ] {
            let b = button(area, state, a, name);
            b.set_child(Some(&row(name, keys)));
            b.set_tooltip_text(None);
            list.append(&b);
            parts.push((b.upcast(), needs));
            if a == Arrange(How::SameHeight) {
                let line = gtk::Separator::new(Horizontal);
                list.append(&line);
                parts.push((line.upcast(), Needs::Several));
            }
        }
        Self {
            pop: popover(area, state, &list),
            parts: Rc::new(parts),
        }
    }
    fn update(&self, b: &Board) {
        let chosen = b.chosen();
        let images = chosen
            .iter()
            .filter(|&&n| matches!(b.doc.items[n].shape, Shape::Image { .. }))
            .count();
        for (part, needs) in self.parts.iter() {
            part.set_visible(match needs {
                Needs::Any => true,
                Needs::Image => images > 0,
                Needs::OneImage => images == 1 && chosen.len() == 1,
                Needs::Several => chosen.len() > 1,
            });
        }
    }
    /// Right-click opens the menu; a right-drag still pans.
    fn on_right_click(&self, area: &gtk::DrawingArea, state: &Shared) {
        self.pop.set_parent(area);
        let pop = self.pop.clone();
        area.connect_unrealize(move |_| {
            if pop.parent().is_some() {
                pop.unparent()
            }
        });
        let click = gtk::GestureClick::builder().button(3).build();
        let start = Rc::new(std::cell::Cell::new([0.; 2]));
        let from = start.clone();
        click.connect_pressed(move |_, _, x, y| from.set([x, y]));
        let (menu, st) = (self.clone(), state.clone());
        let weak = area.downgrade();
        click.connect_released(move |_, _, x, y| {
            if dist(start.get(), [x, y]) > 4. {
                return;
            }
            let mut u = st.borrow_mut();
            if u.editing.is_some() || u.cropping.is_some() || u.hidden {
                return;
            }
            if let Some(n) = u.item_at([x, y]) {
                let id = u.board.doc.items[n].id;
                if !u.board.selection.contains(&id) {
                    u.board.selection = vec![id];
                }
            }
            if u.board.selection.is_empty() {
                return;
            }
            u.tool = Tool::Select;
            menu.update(&u.board);
            drop(u);
            menu.pop
                .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            menu.pop.popup();
            if let Some(area) = weak.upgrade() {
                area.queue_draw()
            }
        });
        area.add_controller(click);
    }
}
fn menu(area: &gtk::DrawingArea, state: &Shared, content: &gtk::Box, tip: &str) -> gtk::MenuButton {
    menu_button(&popover(area, state, content), tip)
}
fn menu_button(pop: &gtk::Popover, tip: &str) -> gtk::MenuButton {
    let menu = gtk::MenuButton::builder()
        .popover(pop)
        .valign(Align::Center)
        .build();
    identify(&menu, tip);
    menu.add_css_class("rd-menu");
    menu
}
fn pin_button(area: &gtk::DrawingArea, state: &Shared) -> gtk::Button {
    let pin = canvas_button(area, state, |area, state| {
        let Some(win) = area.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let Some(surface) = win.surface() else {
            return;
        };
        if let Some(active) = platform::pin::active(&surface) {
            if !platform::pin::set(&surface, !active) {
                state.borrow_mut().show("Could not change window stacking");
                area.queue_draw();
            }
        } else {
            gtk::AlertDialog::builder()
                .message("Always on top")
                .detail(platform::pin::help())
                .build()
                .show(Some(&win));
        }
    });
    pin.set_child(Some(&row("Always on top", "")));
    pin.connect_map(|pin| {
        let active = pin
            .root()
            .and_downcast::<gtk::Window>()
            .and_then(|win| win.surface())
            .and_then(|surface| platform::pin::active(&surface));
        let status = match active {
            Some(true) => "On",
            Some(false) => "Off",
            None => "How to…",
        };
        pin.set_child(Some(&row("Always on top", status)));
        identify(pin, &format!("Always on top: {status}"));
    });
    pin
}
#[test]
#[ignore = "Opens a test window; needs Windows or X11 with an EWMH window manager"]
fn pin_window_round_trip() {
    gtk::init().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let board = Board::open(dir.path().to_owned()).unwrap();
    let state = Rc::new(RefCell::new(Workspace::new(board)));
    let area = canvas::new(&state);
    let win = gtk::Window::builder()
        .title("Refdesk pin test")
        .child(&area)
        .build();
    let pin = pin_button(&area, &state);
    let list = gtk::Box::new(Vertical, 1);
    list.append(&pin);
    let menu = menu(&area, &state, &list, "Test menu");
    let bar = gtk::HeaderBar::new();
    bar.pack_start(&menu);
    win.set_titlebar(Some(&bar));
    win.present();
    let surface = win.surface().unwrap();
    let wait = |expected| {
        let start = Instant::now();
        while !surface.is_mapped()
            || area.width() == 0
            || platform::pin::active(&surface) != Some(expected)
        {
            assert!(start.elapsed().as_secs() < 3, "expected pin = {expected}");
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(false);
    for expected in [true, false] {
        menu.popup();
        pin.emit_clicked();
        wait(expected);
    }
    win.close();
}
fn project_menu(
    area: &gtk::DrawingArea,
    state: &Shared,
    title: &gtk::Label,
) -> (gtk::MenuButton, gtk::Button) {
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
        (SelectAll, "Select all", "Ctrl A"),
    ] {
        if matches!(a, Import | Undo) {
            list.append(&gtk::Separator::new(Horizontal));
        }
        let b = button(area, state, a, name);
        b.set_child(Some(&row(name, keys)));
        b.set_tooltip_text(None);
        list.append(&b);
    }
    let find = canvas_button(area, state, navigator::open);
    find.set_child(Some(&row("Navigate board…", "Ctrl F")));
    list.append(&find);
    list.append(&gtk::Separator::new(Horizontal));
    // Its on/off state is filled in by `sync`.
    let gpu = button(area, state, Gpu, "GPU acceleration");
    list.append(&gpu);
    list.append(&pin_button(area, state));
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
    (file, gpu)
}
fn shortcuts(area: &gtk::DrawingArea, state: &Shared) -> gtk::MenuButton {
    let list = gtk::Box::new(Vertical, 8);
    list.add_css_class("guide");
    for (name, keys) in [
        ("Select / pan", "V / H"),
        ("Pencil / arrow / rectangle / note", "P / A / R / N"),
        ("Eraser / color picker", "E / I"),
        ("Select several", "Drag or Shift click"),
        ("Move without snapping", "Ctrl + drag"),
        ("Select all / duplicate", "Ctrl A / Ctrl D"),
        ("Tidy selection into rows", "Ctrl P"),
        ("Crop image", "C"),
        ("Pan / zoom", "Space + drag / wheel"),
        ("Frame all / selection", "F / Shift F"),
        ("Actual zoom / grid / grayscale", "1 / G / Shift G"),
        ("Edit note / focus image or return", "Double-click"),
        ("Previous / next image", "Page Up / Down"),
        ("Return to previous view", "Alt Left"),
        ("Find, save views and group selection", "Ctrl F"),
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
    custom: gtk::Button,
    size: gtk::Button,
    status: gtk::Label,
    loading: gtk::Spinner,
    loading_since: Option<Instant>,
    canvas: gtk::DrawingArea,
    grid: gtk::Button,
    gray: gtk::Button,
    gpu: gtk::Button,
    item_menus: [ItemMenu; 2],
    edit: gtk::MenuButton,
    zoom: gtk::Button,
    pub help: gtk::MenuButton,
    last: Option<DisplayState>,
}
// Only refresh GTK properties when the corresponding workspace state changes.
#[derive(PartialEq)]
struct DisplayState {
    path: PathBuf,
    revision: u64,
    selection: Vec<u64>,
    width: i32,
    zoom: f64,
    tool: Tool,
    color: String,
    weight: f64,
    grid: bool,
    gray: bool,
    gpu: (bool, bool),
    cropping: bool,
    hidden: bool,
    editing: bool,
}
impl Controls {
    pub fn attach(win: &impl IsA<gtk::Window>, area: &gtk::DrawingArea, state: &Shared) -> Self {
        win.as_ref().add_css_class("rd-window");
        area.add_css_class("rd-canvas");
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
        let (file, gpu) = project_menu(area, state, &title);
        header.pack_start(&file);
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
            (Eraser, "Eraser   E"),
            (Picker, "Color picker   I"),
        ] {
            if matches!(t, Pen | Eraser) {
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
        let custom = canvas_button(area, state, choose_color);
        palette.append(&custom);
        let size = make(Size, "Cycle size");
        palette.append(&size);
        footer.append(&palette);
        let status = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .single_line_mode(true)
            .build();
        let find = canvas_button(area, state, navigator::open);
        find.set_icon_name("system-search-symbolic");
        identify(&find, "Navigate board   Ctrl F");
        footer.append(&find);
        let loading = gtk::Spinner::new();
        loading.set_tooltip_text(Some("Loading visible references…"));
        loading.set_visible(false);
        footer.append(&loading);
        footer.append(&status);
        let item_menus = [ItemMenu::new(area, state), ItemMenu::new(area, state)];
        item_menus[0].on_right_click(area, state);
        let edit = menu_button(&item_menus[1].pop, "Edit the selection");
        edit.set_label("Edit");
        edit.add_css_class("edit");
        footer.append(&edit);
        let gray = make(Gray, "View in grayscale   Shift G");
        let grid = make(Grid, "Toggle grid   G");
        let zoom = make(Actual, "Reset zoom to 100%   1");
        zoom.add_css_class("zoom");
        let help = shortcuts(area, state);
        footer.append(&gray);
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
            custom,
            size,
            status,
            loading,
            loading_since: None,
            canvas: area.clone(),
            grid,
            gray,
            gpu,
            item_menus,
            edit,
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
        // Ignore brief preview bursts. Don't count cancelled or failed requests.
        let busy = if b.images.loading() {
            self.loading_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= Duration::from_millis(250)
        } else {
            self.loading_since = None;
            false
        };
        if self.loading.is_visible() != busy {
            self.loading.set_visible(busy);
            self.loading.set_spinning(busy);
        }
        let next = DisplayState {
            path: b.root.clone(),
            revision: b.doc.revision,
            selection: b.selection.clone(),
            width,
            zoom: b.doc.view.zoom,
            tool: u.tool,
            color: u.color.clone(),
            weight: u.weight,
            grid: u.grid,
            gray: u.gray,
            gpu: (u.gpu, u.gpu_available),
            cropping: u.cropping.is_some(),
            hidden: u.hidden,
            editing: u.editing.is_some(),
        };
        if self.last.as_ref() == Some(&next) {
            return;
        }
        if self.last.as_ref().is_none_or(|last| last.color != u.color) {
            self.custom
                .set_child(Some(&icons::custom_color(u.color.clone())));
            identify(&self.custom, &format!("Choose custom color…   {}", u.color));
        }
        if self.last.as_ref().is_none_or(|last| last.gpu != next.gpu) {
            let state = match next.gpu {
                (false, _) => "Off",
                (true, true) => "On",
                (true, false) => "On, no driver",
            };
            self.gpu.set_child(Some(&row("GPU acceleration", state)));
            identify(&self.gpu, &format!("GPU acceleration: {state}"));
            self.gpu.set_tooltip_text(Some(
                "Draw images with the graphics card. Turn off if the board looks wrong.",
            ));
        }
        self.last = Some(next);
        self.header.set_visible(!u.hidden);
        self.footer.set_visible(!u.hidden);
        let file = b.root.file_name().unwrap_or_default().to_string_lossy();
        self.title
            .set_text(file.strip_suffix(".refdesk").unwrap_or(&file));
        if width < 750 {
            self.header.add_css_class("compact");
            self.footer.add_css_class("compact");
        } else {
            self.header.remove_css_class("compact");
            self.footer.remove_css_class("compact");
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
            choose(b, COLORS[i] == u.color);
        }
        choose(&self.grid, u.grid);
        choose(&self.gray, u.gray);
        if u.gray {
            self.canvas.add_css_class("gray");
        } else {
            self.canvas.remove_css_class("gray");
        }
        let drawing = matches!(u.tool, Tool::Pen | Tool::Arrow | Tool::BoxTool | Tool::Note);
        self.palette.set_visible(drawing);
        for m in &self.item_menus {
            m.update(b);
        }
        self.edit.set_visible(
            matches!(u.tool, Tool::Select | Tool::Pan)
                && !b.selection.is_empty()
                && u.cropping.is_none(),
        );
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
        } else if u.cropping.is_some() {
            "Drag the edges    /    Enter to crop    /    Esc to cancel".into()
        } else if u.tool == Tool::Eraser {
            "Erase whole strokes, rectangles or arrows".into()
        } else if u.tool == Tool::Picker {
            "Click to sample the original color".into()
        } else if drawing {
            String::new()
        } else if b.selection.len() > 1 {
            format!("{} selected", b.selection.len())
        } else if let Some(Shape::Image {
            name,
            source,
            pixels,
            ..
        }) = b
            .selected()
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
