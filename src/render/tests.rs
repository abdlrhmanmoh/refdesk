use super::*;

fn board() -> Result<(tempfile::TempDir, Board)> {
    let dir = tempfile::tempdir()?;
    let mut b = Board::open(dir.path().to_owned())?;
    let path = dir.path().join("colors.png");
    image::RgbaImage::from_fn(6, 4, |x, y| {
        image::Rgba([x as u8 * 45, y as u8 * 80, 200, 255 - y as u8 * 85])
    })
    .save(&path)?;
    b.edit(vec![
        Op::Image {
            path,
            x: 5.,
            y: 10.,
            width: Some(60.),
        },
        Op::Crop {
            id: 1,
            bounds: Some([15., 10., 40., 40.]),
        },
        Op::Rotate { id: 1 },
        Op::Mirror { id: 1 },
        Op::Stroke {
            points: vec![[35., 30.]],
            color: "#01a4be".into(),
            size: 6.,
        },
    ])?;
    b.screen = [120., 100.];
    b.doc.view = View {
        center: [35., 30.],
        zoom: 2.,
    };
    b.selection = vec![1];
    Ok((dir, b))
}

#[test]
fn sample_matches_transformed_translucent_canvas_and_ink() -> Result<()> {
    let (_dir, mut b) = board()?;
    let mut surface = ImageSurface::create(Format::Rgb24, 120, 100)?;
    let (screen, view) = (b.screen, b.doc.view);
    canvas(
        &Context::new(&surface)?,
        &mut b,
        screen,
        view,
        Overlays::default(),
    );
    let stride = surface.stride() as usize;
    let data = surface.data()?;
    for (x, y) in [(16, 42), (24, 27), (43, 36), (78, 74), (95, 20), (60, 50)] {
        let offset = y * stride + x * 4;
        let rgb = u32::from_ne_bytes(data[offset..offset + 4].try_into()?) & 0xffffff;
        let p = [x as f64 + 0.9, y as f64 + 0.1];
        assert_eq!(sample(&mut b, p)?, format!("#{rgb:06x}"), "at {p:?}");
    }
    Ok(())
}

#[test]
fn pending_image_only_blocks_pixels_that_depend_on_it() -> Result<()> {
    let (_dir, mut b) = board()?;
    b.images.background(&b.storage);
    assert_eq!(sample(&mut b, [19., 45.])?, BG);
    assert!(sample(&mut b, [30., 45.]).is_err());
    assert_eq!(sample(&mut b, [60., 50.])?, "#01a4be");
    assert_eq!(b.images.len(), 0);
    Ok(())
}

#[test]
fn offscreen_references_wait_until_they_enter_the_viewport() -> Result<()> {
    let (_dir, mut b) = board()?;
    let screen = b.screen;
    let mut view = b.doc.view;
    let visible = view.center;
    let surface = ImageSurface::create(Format::Rgb24, 120, 100)?;
    let c = Context::new(&surface)?;
    b.images.background(&b.storage);
    view.center = [1000., 1000.];
    canvas(&c, &mut b, screen, view, Overlays::default());
    b.images.finish_frame();
    assert!(b.images.settled());
    assert_eq!(b.images.len(), 0);
    view.center = visible;
    canvas(&c, &mut b, screen, view, Overlays::default());
    b.images.finish_frame();
    assert!(
        !b.images.settled(),
        "visible image should have queued a preview"
    );
    Ok(())
}

#[test]
fn overview_matches_integer_pan_and_invalidates_on_edit() -> Result<()> {
    let (_dir, mut b) = board()?;
    let mut item = b.doc.items[0].clone();
    b.doc.items_mut().clear();
    b.selection.clear();
    for id in 1..=500 {
        item.id = id;
        b.doc.items_mut().push(item.clone());
    }
    let mut layer = None;
    let screen = [120., 100.];
    let mut cached = ImageSurface::create(Format::Rgb24, 120, 100)?;
    let mut direct = ImageSurface::create(Format::Rgb24, 120, 100)?;
    assert!(Overview::pan(
        &mut layer,
        &Context::new(&cached)?,
        &mut b,
        screen,
        Overlays::default()
    ));
    assert!(layer.is_some());
    b.doc.view.center[0] += 10.;
    assert!(Overview::pan(
        &mut layer,
        &Context::new(&cached)?,
        &mut b,
        screen,
        Overlays::default()
    ));
    let view = b.doc.view;
    canvas(
        &Context::new(&direct)?,
        &mut b,
        screen,
        view,
        Overlays::default(),
    );
    assert_eq!(&*cached.data()?, &*direct.data()?);

    // Same item count and view, but now one reference extends past the screen.
    b.doc.items_mut()[0].bounds[0] = 500.;
    assert!(!Overview::pan(
        &mut layer,
        &Context::new(&cached)?,
        &mut b,
        screen,
        Overlays::default()
    ));
    assert!(layer.is_none());
    Ok(())
}
