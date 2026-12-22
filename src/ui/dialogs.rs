//! Runs an action. The ones that need a file dialog finish asynchronously.
use super::*;

pub(super) fn dispatch(area: &gtk::DrawingArea, state: &Shared, a: Action) {
    if matches!(a, New | Open | SaveAs | Folder) {
        projects(area, state, a);
    } else if matches!(a, Import | Export) {
        let win = area.root().unwrap().downcast::<gtk::Window>().unwrap();
        let state = state.clone();
        let area = area.clone();
        let dialog = gtk::FileDialog::new();
        if a == Import {
            dialog.set_title("Add references");
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Images"));
            for ext in ["png", "jpg", "jpeg", "gif", "webp", "bmp"] {
                filter.add_suffix(ext)
            }
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
            dialog.open_multiple(Some(&win), gio::Cancellable::NONE, move |result| {
                if let Ok(files) = result {
                    let paths = files
                        .iter::<gio::File>()
                        .filter_map(|f| f.ok()?.path())
                        .collect();
                    let mut u = state.borrow_mut();
                    let p = u.board.screen.map(|x| x / 2.);
                    let r = u.add(paths, p);
                    u.report(r);
                    area.queue_draw()
                }
            })
        } else {
            dialog.set_initial_name(Some("refdesk.png"));
            dialog.save(Some(&win), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|f| f.path()) {
                    let mut u = state.borrow_mut();
                    let r = u.export(path);
                    u.report(r);
                    area.queue_draw()
                }
            })
        }
    } else {
        let mut u = state.borrow_mut();
        let r = u.action(a);
        u.report(r);
        area.queue_draw()
    }
}
pub(super) fn projects(area: &gtk::DrawingArea, state: &Shared, action: Action) {
    let win = area.root().unwrap().downcast::<gtk::Window>().unwrap();
    let dialog = gtk::FileDialog::new();
    let area = area.clone();
    let state = state.clone();
    let parent = win.clone();
    let chosen = move |result: Result<gio::File, glib::Error>| {
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        let mut u = state.borrow_mut();
        let operation = || -> Result<()> {
            ensure!(
                u.batch.is_none() && u.drag.is_none(),
                "Finish the current import first"
            );
            let center = u.board.screen.map(|a| a / 2.);
            if action == Folder {
                return u.add(vec![path], center);
            }
            if action == SaveAs {
                u.before_save_as();
            } else {
                u.checkpoint()?;
            }
            let b = match action {
                Open if crate::project::root(&path)? == u.board.root => return Ok(()),
                Open => crate::project::Session::open(&path, false)?,
                New => crate::project::Session::create(&path, None)?,
                _ => crate::project::Session::create(&path, Some(&u.board))?,
            };
            let mut next = Workspace::start(b)?;
            crate::project::remember(&next.board.root)?;
            next.board.screen = u.board.screen;
            win.set_title(Some(&format!(
                "Refdesk — {}",
                next.board
                    .root
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            )));
            *u = next;
            Ok(())
        };
        let r = operation();
        u.report(r);
        area.queue_draw()
    };
    if action == Folder {
        dialog.set_title("Import an image folder");
        dialog.select_folder(Some(&parent), gio::Cancellable::NONE, chosen)
    } else if action == Open {
        dialog.set_title("Open a .refdesk file or a folder’s board.json");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Refdesk projects"));
        filter.add_suffix("refdesk");
        filter.add_pattern("board.json");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog.open(Some(&parent), gio::Cancellable::NONE, chosen)
    } else {
        dialog.set_title(if action == New {
            "New project"
        } else {
            "Save project as"
        });
        dialog.set_initial_name(Some("Study.refdesk"));
        dialog.save(Some(&parent), gio::Cancellable::NONE, chosen)
    }
}
