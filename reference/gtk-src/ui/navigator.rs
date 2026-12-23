//! A searchable navigator, built only when opened. GTK recycles the visible rows.
use super::*;
use gtk::Orientation::{Horizontal, Vertical};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
enum Target {
    View,
    Group { saved: bool },
    Item(u64),
}
struct Hit {
    target: Target,
    name: String,
    label: String,
    search: String,
}
impl Hit {
    fn new(target: Target, kind: &str, name: &str) -> Self {
        let label = format!("{kind}    {name}").replace(['\n', '\r', '\0'], " ");
        Self {
            target,
            name: name.to_owned(),
            search: label.to_lowercase(),
            label,
        }
    }
    fn removable(&self) -> bool {
        matches!(self.target, Target::View | Target::Group { saved: true })
    }
    fn visit(&self, u: &mut Workspace) -> Result<()> {
        match self.target {
            Target::View => u.board.recall_view(&self.name)?,
            Target::Group { .. } => u.board.focus_group(&self.name)?,
            Target::Item(id) => return u.visit_image(id),
        }
        u.forget_view();
        u.wheel = None;
        u.dirty = Some(Instant::now());
        Ok(())
    }
}

fn entries(b: &Board) -> Vec<Hit> {
    let nav = &b.doc.navigation;
    let mut hits = Vec::with_capacity(b.doc.items.len());
    for name in nav.views.keys() {
        hits.push(Hit::new(Target::View, "View", name));
    }
    let mut paths = BTreeSet::new();
    for path in nav.groups.keys() {
        paths.insert(path.as_str());
        for (end, _) in path.match_indices('/') {
            paths.insert(&path[..end]);
        }
    }
    for path in paths {
        let saved = nav.groups.contains_key(path);
        hits.push(Hit::new(
            Target::Group { saved },
            if saved { "Group" } else { "Folder" },
            path,
        ));
    }
    for i in b.doc.items.iter() {
        let (kind, name) = match &i.shape {
            Shape::Image { name, source, .. } => ("Image", source.as_ref().unwrap_or(name)),
            Shape::Note { text, .. } => ("Note", text),
            _ => continue,
        };
        hits.push(Hit::new(
            Target::Item(i.id),
            &format!("{kind} #{}", i.id),
            name,
        ));
    }
    hits
}

fn selected(selection: &gtk::SingleSelection) -> Option<glib::BoxedAnyObject> {
    selection.selected_item()?.downcast().ok()
}

pub(super) fn open(area: &gtk::DrawingArea, state: &Shared) {
    let Some(parent) = area.root().and_downcast::<gtk::Window>() else {
        return;
    };
    let mut u = state.borrow_mut();
    if u.cropping.is_some() || u.drag.is_some() || u.editing.is_some() {
        u.show("Finish the current edit before navigating");
        area.queue_draw();
        return;
    }
    u.wheel = None;
    let board = &u.board;
    let root = board.root.clone();
    let revision = board.doc.revision;
    let original_selection = board.selection.clone();
    let count = original_selection.len();
    let camera = board.doc.view;
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    store.extend_from_slice(
        &entries(board)
            .into_iter()
            .map(glib::BoxedAnyObject::new)
            .collect::<Vec<_>>(),
    );
    drop(u);

    let win = gtk::Window::builder()
        .transient_for(&parent)
        .modal(true)
        .destroy_with_parent(true)
        .title("Navigate board")
        .default_width(480)
        .default_height(440)
        .build();
    win.add_css_class("rd-navigator");
    let body = gtk::Box::new(Vertical, 10);
    body.set_margin_top(14);
    body.set_margin_bottom(14);
    body.set_margin_start(14);
    body.set_margin_end(14);
    win.set_child(Some(&body));
    let search = gtk::Entry::builder()
        .placeholder_text("Find images, notes, groups or saved views…")
        .build();
    body.append(&search);
    let filter = gtk::CustomFilter::new(|_| true);
    let results = gtk::FilterListModel::new(Some(store), Some(filter.clone()));
    let selection = gtk::SingleSelection::new(Some(results));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let label = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .single_line_mode(true)
            .build();
        object
            .downcast_ref::<gtk::ListItem>()
            .unwrap()
            .set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let row = object.downcast_ref::<gtk::ListItem>().unwrap();
        let label = row.child().and_downcast::<gtk::Label>().unwrap();
        let value = row.item().and_downcast::<glib::BoxedAnyObject>().unwrap();
        label.set_text(&value.borrow::<Hit>().label);
    });
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory));
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    body.append(&scroll);
    let actions = gtk::Box::new(Horizontal, 8);
    let status = gtk::Label::builder().xalign(0.).hexpand(true).build();
    let remove = gtk::Button::with_label("Remove");
    remove.set_tooltip_text(Some(
        "Remove the saved name only, not its contents. Undo with Ctrl Z.",
    ));
    let go = gtk::Button::with_label("Go to");
    go.add_css_class("suggested-action");
    actions.append(&status);
    actions.append(&remove);
    actions.append(&go);
    body.append(&actions);
    body.append(&gtk::Separator::new(Horizontal));
    let name = gtk::Entry::builder()
        .placeholder_text("New name, e.g. Lighting or People/Hands")
        .build();
    body.append(&name);
    let save = gtk::Box::new(Horizontal, 8);
    let view = gtk::Button::with_label("Save current view");
    let group = gtk::Button::with_label(&format!("Group selection ({count})"));
    group.set_sensitive(count > 0);
    group.set_tooltip_text(Some(
        "Select items before opening Navigate. Use / for nested groups.",
    ));
    save.append(&view);
    save.append(&group);
    body.append(&save);
    let error = gtk::Label::builder()
        .xalign(0.)
        .wrap(true)
        .visible(false)
        .build();
    error.add_css_class("error");
    body.append(&error);

    let refresh = {
        let (go, remove) = (go.downgrade(), remove.downgrade());
        move |selection: &gtk::SingleSelection| {
            let hit = selected(selection);
            if let (Some(go), Some(remove)) = (go.upgrade(), remove.upgrade()) {
                go.set_sensitive(hit.is_some());
                remove.set_visible(hit.is_some_and(|h| h.borrow::<Hit>().removable()));
            }
            let n = selection.n_items();
            status.set_text(&match n {
                0 => "No matches".into(),
                1 => "1 result".into(),
                _ => format!("{n} results"),
            });
        }
    };
    refresh(&selection);
    selection.connect_selected_item_notify(refresh.clone());
    let sel = selection.clone();
    search.connect_changed(move |entry| {
        let q = entry.text().trim().to_lowercase();
        filter.set_filter_func(move |obj| {
            obj.downcast_ref::<glib::BoxedAnyObject>()
                .unwrap()
                .borrow::<Hit>()
                .search
                .contains(&q)
        });
        if sel.n_items() > 0 {
            sel.set_selected(0);
        }
        scroll.vadjustment().set_value(0.);
        refresh(&sel);
    });
    let activate = go.clone();
    search.connect_activate(move |_| {
        if activate.is_sensitive() {
            activate.emit_clicked();
        }
    });
    let down = gtk::EventControllerKey::new();
    let results_list = list.downgrade();
    down.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Down
            && let Some(list) = results_list.upgrade()
        {
            list.grab_focus();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    search.add_controller(down);
    let activate = go.clone();
    let sel = selection.clone();
    list.connect_activate(move |_, index| {
        sel.set_selected(index);
        activate.emit_clicked();
    });

    let original_selection = Rc::new(original_selection);
    enum Command {
        Go,
        Remove,
        SaveView,
        SaveGroup,
    }
    for (button, action) in [
        (go, Command::Go),
        (remove, Command::Remove),
        (view, Command::SaveView),
        (group, Command::SaveGroup),
    ] {
        let (state, area, win) = (state.clone(), area.downgrade(), win.downgrade());
        let (selection, name, error) = (selection.clone(), name.clone(), error.clone());
        let root = root.clone();
        let original_selection = original_selection.clone();
        button.connect_clicked(move |_| {
            let mut u = state.borrow_mut();
            let result = (|| -> Result<()> {
                ensure!(
                    u.board.root == root && u.board.doc.revision == revision,
                    "The board changed. Reopen Navigate to refresh it."
                );
                let text = name.text();
                match action {
                    Command::SaveView => {
                        ensure!(
                            u.board.doc.view.center == camera.center
                                && u.board.doc.view.zoom == camera.zoom,
                            "The view changed. Reopen Navigate to save the new view."
                        );
                        u.board.save_view(&text)?;
                    }
                    Command::SaveGroup => {
                        ensure!(
                            u.board.selection == *original_selection,
                            "The selection changed. Reopen Navigate to refresh it."
                        );
                        u.board.save_group(&text)?;
                    }
                    Command::Go | Command::Remove => {
                        let Some(value) = selected(&selection) else {
                            return Ok(());
                        };
                        let hit = value.borrow::<Hit>();
                        if matches!(action, Command::Go) {
                            hit.visit(&mut u)?;
                            u.tool = Tool::Select;
                            return Ok(());
                        }
                        match hit.target {
                            Target::View => u.board.remove_view(&hit.name)?,
                            Target::Group { saved: true } => u.board.remove_group(&hit.name)?,
                            _ => return Ok(()),
                        }
                    }
                }
                let message = match action {
                    Command::SaveView => "View saved",
                    Command::SaveGroup => "Group saved",
                    _ => "Saved name removed",
                };
                u.show(platform::keys(&format!("{message}   ·   Ctrl Z to undo")));
                Ok(())
            })();
            drop(u);
            if let Err(e) = result {
                error.set_text(&e.to_string());
                error.set_visible(true);
            } else if let Some(win) = win.upgrade() {
                win.close();
                if let Some(area) = area.upgrade() {
                    area.queue_draw();
                }
            }
        });
    }
    let keys = gtk::EventControllerKey::new();
    let weak = win.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            if let Some(win) = weak.upgrade() {
                win.close();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.add_controller(keys);
    win.present();
    search.grab_focus();
}
