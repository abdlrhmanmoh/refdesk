use super::*;

fn pixel() -> Pixels {
    Pixels {
        w: 1,
        h: 1,
        bytes: vec![255; 4],
    }
}

#[test]
fn preview_then_detail_and_cancel_stale_work() {
    // Control completion explicitly so the test doesn't race background workers.
    let (tx, jobs) = mpsc::sync_channel(QUEUE_LEN);
    let (results, rx) = mpsc::sync_channel(QUEUE_LEN);
    let mut cache = Cache {
        workers: Some(Workers { tx, rx }),
        ..Default::default()
    };
    let key = "sample.jpg";
    cache.request(key, 1024, true);
    cache.request(key, 48, true);
    cache.finish_frame();
    let preview = jobs.try_recv().unwrap();
    assert_eq!(preview.tier, 128);
    assert!(jobs.try_recv().is_err());
    results.send((preview, Some(Ok(pixel())))).unwrap();
    assert!(cache.pump());
    assert_eq!(cache.resident_tier(key), 128);

    cache.request(key, 1024, false);
    cache.finish_frame();
    let upgrade = jobs.try_recv().unwrap();
    assert_eq!(upgrade.tier, 1024);
    cache.request(key, 256, false);
    cache.request(key, 1024, false);
    cache.finish_frame();
    assert!(
        !upgrade.cancelled.load(Ordering::Relaxed),
        "another placement still needs detail"
    );
    cache.request(key, 256, false);
    cache.finish_frame();
    assert!(upgrade.cancelled.load(Ordering::Relaxed));
    // A decode that finished after zooming out must not replace the preview.
    results.send((upgrade, Some(Ok(pixel())))).unwrap();
    assert!(cache.pump());
    assert_eq!(cache.resident_tier(key), 128);
    assert_eq!(cache.queued_bytes, 0);

    cache.request(key, 256, false);
    cache.finish_frame();
    let retry = jobs.try_recv().unwrap();
    cache.finish_frame(); // Panned off screen before the worker started.
    assert!(retry.cancelled.load(Ordering::Relaxed));
    results.send((retry, None)).unwrap();
    assert!(cache.pump());
    assert!(cache.settled());
    assert_eq!(cache.queued_bytes, 0);
}

#[test]
fn interactive_tiers_do_not_reduce_export_resolution() {
    assert_eq!(tier_for(128., true), 128);
    assert_eq!(tier_for(129., true), 256);
    assert_eq!(tier_for(256., true), 256);
    assert_eq!(tier_for(257., true), 512);
    assert_eq!(tier_for(129., false), 512);
    assert_eq!(tier_for(5000., true), 4096);
}
