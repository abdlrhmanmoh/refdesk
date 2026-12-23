use super::*;
use std::sync::mpsc;

const TIMEOUT: Duration = Duration::from_secs(15);

fn next_save(b: &mut Board) -> Result<bool> {
    let start = Instant::now();
    loop {
        if let Some(result) = b.poll_save() {
            return result;
        }
        assert!(start.elapsed() < TIMEOUT, "no save completion");
        thread::sleep(Duration::from_millis(1));
    }
}

fn assert_packed(saved: &Board, expected: &Board) {
    assert_eq!(json!(saved.doc), json!(expected.doc));
    let index = package(saved).index();
    assert_eq!(index.preview_revision, expected.doc.revision);
    assert!(
        index.read("preview.png", 8 << 20).unwrap() == preview(&saved.storage, &saved.doc).unwrap()
    );
    let key = keys(&saved.doc).into_iter().next().unwrap();
    assert!(saved.storage.image(&key).unwrap() == IMAGE);
    assert!(saved.storage.thumb(&key).unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn checkpoint_publishes_latest_history_and_new_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = project::create(&dir.path().join("packed.refdesk"), None).unwrap();
    b.background_saves().unwrap();
    let path = dir.path().join("camera.png");
    fs::write(&path, IMAGE).unwrap();
    b.edit(vec![Op::Image {
        path: path.clone(),
        x: 0.,
        y: 0.,
        width: Some(540.),
    }])
    .unwrap();
    fs::remove_file(path).unwrap();
    for x in 1..=20 {
        b.edit(vec![Op::Transform {
            id: 1,
            x: Some(x as f64),
            y: None,
            scale: None,
        }])
        .unwrap();
    }
    b.edit(vec![Op::Delete { id: 1 }]).unwrap();
    b.history(false).unwrap();
    b.history(true).unwrap();
    b.history(false).unwrap();
    assert_eq!(b.doc.items[0].bounds[0], 20.);
    b.doc.view.center = [73., -12.];
    b.save().unwrap();
    b.checkpoint().unwrap();
    assert_packed(&project::open(&b.root).unwrap(), &b);
}

#[test]
fn camera_only_autosave_does_not_need_a_new_revision() {
    let (_dir, mut b) = fixture();
    b.background_saves().unwrap();
    let revision = b.doc.revision;
    b.doc.view.zoom = 2.5;
    b.save().unwrap();
    assert!(!next_save(&mut b).unwrap());
    let saved = project::open(&b.root).unwrap();
    assert_eq!(saved.doc.revision, revision);
    assert_eq!(saved.doc.view.zoom, 2.5);

    // The fixture still has the initial empty preview. A manual save must refresh it.
    b.request_save().unwrap();
    assert!(next_save(&mut b).unwrap());
    assert_packed(&project::open(&b.root).unwrap(), &b);
}

#[test]
fn blocked_autosave_does_not_block_edits_or_history() {
    let (_dir, mut b) = fixture();
    b.background_saves().unwrap();
    let index = package(&b).index();
    let (locked, ready) = mpsc::channel();
    let (release, done) = mpsc::channel();
    let blocker = thread::spawn(move || {
        // Autosave reads the existing preview from this ZIP reader.
        let _guard = index.reader.lock().unwrap();
        locked.send(()).unwrap();
        // Release even on regression, so a synchronous edit fails rather than hangs.
        done.recv_timeout(TIMEOUT)
    });
    ready.recv_timeout(TIMEOUT).unwrap();
    b.edit(vec![Op::Mirror { id: 1 }]).unwrap();
    b.history(false).unwrap();
    b.history(true).unwrap();
    assert!(b.poll_save().is_none());
    let (reply, ack) = mpsc::channel();
    crate::bridge::Request {
        name: "board_history".into(),
        args: json!({}),
        reply,
    }
    .respond(&b, json!({"revision": b.doc.revision}));
    assert!(matches!(ack.try_recv(), Err(mpsc::TryRecvError::Empty)));
    let _ = release.send(());
    blocker
        .join()
        .unwrap()
        .expect("foreground waited on the archive lock");
    assert_eq!(
        ack.recv_timeout(TIMEOUT).unwrap()["revision"],
        b.doc.revision
    );
    assert!(!next_save(&mut b).unwrap());
    b.checkpoint().unwrap();
    assert_packed(&project::open(&b.root).unwrap(), &b);
}

#[test]
fn external_commit_survives_conflict_and_local_work_can_be_saved_as() {
    let (dir, mut b) = fixture();
    b.background_saves().unwrap();
    let mut other = project::open(&b.root).unwrap();
    other.edit(vec![Op::Delete { id: 1 }]).unwrap();
    let committed = fs::read(&b.root).unwrap();

    b.edit(vec![Op::Mirror { id: 1 }]).unwrap();
    let local = json!(b.doc);
    let err = next_save(&mut b).unwrap_err();
    assert!(format!("{err:#}").contains("changed outside"), "{err:#}");
    assert!(b.checkpoint().is_err());
    assert_eq!(json!(b.doc), local);
    assert!(matches!(
        b.doc.items[0].shape,
        Shape::Image { mirror: true, .. }
    ));
    let recovered = project::create(&dir.path().join("Recovered.refdesk"), Some(&b)).unwrap();
    assert_packed(&recovered, &b);
    assert!(fs::read(&b.root).unwrap() == committed);
}

#[test]
fn a_pending_manual_save_keeps_its_preview_when_later_edits_coalesce() {
    let (_dir, mut b) = fixture();
    b.background_saves().unwrap();
    let (release, wait) = mpsc::channel();
    b.after_save(move |_| wait.recv_timeout(TIMEOUT).unwrap());
    b.request_save().unwrap();
    for _ in 0..5 {
        b.edit(vec![Op::Mirror { id: 1 }]).unwrap();
    }
    release.send(()).unwrap();
    assert!(next_save(&mut b).unwrap());
    assert!(
        !b.save_pending(),
        "there should be only one queued snapshot"
    );
    assert_packed(&project::open(&b.root).unwrap(), &b);
}

#[test]
fn directory_conflict_is_reported_to_bridge_and_preserves_the_external_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Board::open(dir.path().to_owned()).unwrap();
    b.save().unwrap();
    b.background_saves().unwrap();
    let path = b.root.join("board.json");
    let external = b"external changes";
    fs::write(&path, external).unwrap();
    let args = json!({"ops":[{"op":"rect","bounds":[10,10,40,40]}]});
    let response = handle(&mut b, "board_edit", &args).unwrap();
    let (reply, ack) = mpsc::channel();
    crate::bridge::Request {
        name: "board_edit".into(),
        args,
        reply,
    }
    .respond(&b, response);
    let response = ack.recv_timeout(TIMEOUT).unwrap();
    assert!(response["error"].as_str().unwrap().contains("not saved"));
    assert!(next_save(&mut b).is_err());
    assert!(b.checkpoint().is_err());
    assert_eq!(b.doc.items.len(), 1);
    assert_eq!(fs::read(path).unwrap(), external);
}

#[test]
fn directory_autosave_finishes_without_another_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Board::open(dir.path().to_owned()).unwrap();
    b.background_saves().unwrap();
    b.edit(vec![Op::Rect {
        bounds: [1., 2., 30., 40.],
        color: crate::board::CORAL.into(),
        size: 3.,
    }])
    .unwrap();
    assert!(!next_save(&mut b).unwrap());
    assert_eq!(json!(project::open(&b.root).unwrap().doc), json!(b.doc));
}
