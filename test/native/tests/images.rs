use ink_core::{ImageUpdate, NativeRequestKind};
use ink_test::{SceneApp, command};
use std::collections::HashMap;

#[test]
fn screen_reveal_waits_only_for_visible_images_while_overscan_images_keep_loading() {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    let requests: HashMap<_, _> = std::iter::from_fn(|| app.engine.take_native_request())
        .map(|request| {
            assert_eq!(request.kind(), NativeRequestKind::Image);
            let url = serde_json::from_str::<serde_json::Value>(request.payload()).unwrap()["url"]
                .as_str().unwrap().to_owned();
            (url, request.id())
        })
        .collect();
    assert_eq!(requests.len(), 4, "images below the viewport must still be prefetched");
    assert!(!app.engine.screen_images_ready());

    assert_eq!(
        app.engine.complete_native_image(requests["https://example.com/visible.png"], 1, 1, vec![0; 4], None),
        ImageUpdate::Visible
    );
    assert!(app.engine.screen_images_ready(), "offscreen images must not delay the screen");
    assert!(
        app.engine.take_native_request().is_none(),
        "offscreen requests must not be cancelled"
    );
    for name in ["below-1", "below-2", "below-3"] {
        let id = requests[&format!("https://example.com/{name}.png")];
        assert_eq!(
            app.engine.complete_native_image(id, 1, 1, vec![0; 4], None),
            ImageUpdate::Offscreen,
            "an offscreen image must not be presented as a visible change"
        );
    }
    assert_eq!(app.engine.scene().images.len(), 4, "offscreen images must be ready for scrolling");
}

#[test]
fn idle_trim_frees_hidden_pixels_and_preserves_active_draws() {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    let requests: Vec<_> = std::iter::from_fn(|| app.engine.take_native_request()).collect();
    assert_eq!(requests.len(), 4);
    for request in requests {
        app.engine.complete_native_image(request.id(), 512, 512, vec![0; 1024 * 1024], None);
    }
    app.engine.trim_idle_images();
    assert!(app.engine.screen_images_ready());
    assert_eq!(app.engine.image_texture_budget(), 60 * 1024 * 1024);
    command(&app.runtime, "hide");
    app.pump_until(|app| app.labels().contains(&"Hidden".into()));
    assert_eq!(app.engine.image_texture_budget(), 60 * 1024 * 1024);
    app.engine.trim_idle_images();
    assert_eq!(app.engine.image_texture_budget(), 64 * 1024 * 1024);
    command(&app.runtime, "show");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    let reloads: Vec<_> = std::iter::from_fn(|| app.engine.take_native_request()).collect();
    assert_eq!(reloads.len(), 4);
    assert!(reloads.iter().any(|r| r.payload().contains("visible.png")));
}

fn open_albums() -> SceneApp {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    command(&app.runtime, "albums");
    app.pump_until(|app| app.engine.list_viewports_ready() && app.labels().contains(&"Album 0".into()));
    app
}

fn album_requests(app: &mut SceneApp) -> Vec<(usize, u64)> {
    std::iter::from_fn(|| app.engine.take_native_request())
        .filter(|request| request.kind() == NativeRequestKind::Image)
        .map(|request| {
            let payload: serde_json::Value = serde_json::from_str(request.payload()).unwrap();
            let url = payload["url"].as_str().unwrap();
            let row = url.strip_prefix("https://example.com/album-").unwrap().strip_suffix(".png").unwrap();
            (row.parse().unwrap(), request.id())
        }).collect()
}

fn album_rows(requests: &[(usize, u64)]) -> Vec<usize> {
    requests.iter().map(|&(row, _)| row).collect()
}

#[test]
fn album_prefetch_yields_to_visible_rows_and_follows_scroll_jumps() {
    let mut app = open_albums();
    let first = album_requests(&mut app);
    // Seven covers intersect the viewport, including the partial bottom row.
    assert_eq!(album_rows(&first), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    for &(_, id) in &first[..7] {
        assert_eq!(app.engine.complete_native_image(id, 1, 1, vec![255; 4], None), ImageUpdate::Visible);
    }
    assert!(album_requests(&mut app).is_empty(), "three offscreen downloads are still active");
    assert_eq!(app.engine.complete_native_image(first[8].1, 1, 1, vec![255; 4], None), ImageUpdate::Offscreen);
    assert_eq!(album_rows(&album_requests(&mut app)), [10]);

    assert!(app.engine.scroll_by(10_000.0));
    app.refresh();
    assert_eq!(album_rows(&album_requests(&mut app)), [17, 18, 19, 20, 21, 22, 23]);
    // Finishing a prefetch frees a slot for the nearest row above the new viewport.
    assert_eq!(app.engine.complete_native_image(first[7].1, 1, 1, vec![255; 4], None), ImageUpdate::Offscreen);
    assert_eq!(album_rows(&album_requests(&mut app)), [16]);
}

#[test]
fn a_short_scroll_promotes_waiting_covers_and_leaving_cancels_only_active_downloads() {
    let mut app = open_albums();
    let first = album_requests(&mut app);
    for &(_, id) in &first[..7] {
        app.engine.complete_native_image(id, 1, 1, vec![255; 4], None);
    }
    assert!(app.engine.scroll_by(700.0));
    let next = album_requests(&mut app);
    assert_eq!(album_rows(&next), [10, 11, 12, 13, 14]);
    let mut active: Vec<_> = first[7..].iter().chain(&next).map(|&(_, id)| id).collect();
    command(&app.runtime, "hide");
    app.pump_until(|app| app.labels().contains(&"Hidden".into()));
    let mut cancelled: Vec<_> = std::iter::from_fn(|| app.engine.take_native_request()).map(|request| {
        assert_eq!(request.kind(), NativeRequestKind::Cancel);
        request.id()
    }).collect();
    active.sort_unstable();
    cancelled.sort_unstable();
    assert_eq!(cancelled, active);
}

#[test]
fn a_new_album_list_reveals_its_first_covers_together() {
    let mut app = open_albums();
    let covers: HashMap<_, _> = album_requests(&mut app).into_iter().collect();
    for row in [6, 2, 5, 0, 4, 1, 3] {
        assert!(!app.engine.screen_images_ready());
        let id = covers[&row];
        assert_eq!(app.engine.complete_native_image(id, 1, 1, vec![255; 4], None), ImageUpdate::Visible);
    }
    assert!(app.engine.screen_images_ready());
    assert_eq!(app.engine.scene().images.len(), 7);
    assert!(app.engine.scroll_by(500.0));
    app.refresh();
    assert!(app.engine.screen_images_ready(), "scrolling must not reopen the wait");
}

#[test]
fn slow_covers_do_not_hold_the_list_for_the_full_image_timeout() {
    let mut app = open_albums();
    assert!((1..=100).contains(&app.engine.image_wait_remaining_ms()));
    std::thread::sleep(std::time::Duration::from_millis(110));
    assert!(app.engine.screen_images_ready());
    assert!(app.engine.scroll_by(500.0));
    app.refresh();
    assert!(app.engine.screen_images_ready());
}

#[test]
fn library_rows_are_usable_before_their_artwork_arrives() {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    command(&app.runtime, "library");
    app.pump_until(|app| app.labels().contains(&"Album".into()));
    let mut requests = Vec::new();
    while let Some(request) = app.engine.take_native_request() {
        if request.payload().contains("album.png") || request.payload().contains("badge.png") {
            requests.push(request.id());
        }
    }
    assert_eq!(requests.len(), 2);
    assert!(app.engine.screen_images_ready());
    assert!(app.engine.scene().images.is_empty());
    for id in requests.into_iter().rev() {
        assert_eq!(app.engine.complete_native_image(id, 1, 1, vec![255; 4], None), ImageUpdate::Visible);
    }
    assert_eq!(app.engine.scene().images.len(), 2);
    assert!(app.engine.scene().images[0].rect.y < app.engine.scene().images[1].rect.y);
}

#[test]
fn only_secondary_thumbnails_reveal_automatically() {
    for (mode, ready) in [("thumbnail", true), ("required", false), ("alone", false)] {
        let mut app = SceneApp::new("images");
        app.pump_until(|app| app.labels().contains(&"Images".into()));
        command(&app.runtime, mode);
        app.pump_until(|app| app.labels().contains(&"Profile".into()));
        let image = std::iter::from_fn(|| app.engine.take_native_request())
            .find(|request| request.payload().contains("profile.png")).unwrap();
        assert_eq!(app.engine.screen_images_ready(), ready, "{mode}");
        assert_eq!(app.engine.complete_native_image(image.id(), 1, 1, vec![255; 4], None), ImageUpdate::Visible);
        assert!(app.engine.screen_images_ready());
        assert_eq!(app.engine.scene().images.len(), 1);
    }
}

fn sweep_gallery(mut observe: impl FnMut(&ink_core::Engine)) -> HashMap<String, usize> {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    command(&app.runtime, "gallery");
    app.pump_until(|app| app.labels().contains(&"Gallery".into()));
    assert_eq!(app.native_list_creates, 1);
    let mut requests = HashMap::new();
    for delta in [500.0, -500.0, 500.0, -500.0] {
        loop {
            while let Some(request) = app.engine.take_native_request() {
                if request.kind() != NativeRequestKind::Image { continue; }
                assert!(request.payload().contains("cover-"));
                *requests.entry(request.payload().to_owned()).or_insert(0) += 1;
                app.engine.complete_native_image(request.id(), 512, 512, vec![255; 1024 * 1024], None);
            }
            assert!(!app.engine.scene().images.is_empty());
            observe(&app.engine);
            if !app.engine.scroll_by(delta) { break; }
            app.refresh();
        }
    }
    requests
}

#[test]
fn reversing_a_gallery_reuses_decodes_and_leaves_room_for_draws() {
    let requests = sweep_gallery(|engine| {
        assert!(engine.image_texture_budget() >= engine.scene().images.len() * 1024 * 1024);
    });
    assert_eq!(requests.len(), 48);
    assert_eq!(requests.values().sum::<usize>(), 48, "each image should decode only once");
}

#[test]
#[ignore = "requires the offscreen Vulkan runtime from scripts/setup-design-renderer"]
fn active_gallery_draws_count_towards_the_texture_budget() {
    use ink_renderer_vulkan::{RenderOutcome, Renderer};

    let mut renderer = Renderer::offscreen(1080, 1240).unwrap();
    sweep_gallery(|engine| {
        let budget = engine.image_texture_budget();
        renderer.set_image_cache_budget(budget);
        assert!(matches!(renderer.render(engine.scene()).unwrap(), RenderOutcome::Presented));
        assert!(renderer.memory_metrics().image_texture_bytes <= budget);
    });
}

fn open_saved_tab() -> SceneApp {
    let mut app = SceneApp::new("images");
    app.pump_until(|app| app.labels().contains(&"Images".into()));
    command(&app.runtime, "tabs");
    app.pump_until(|app| app.labels().contains(&"Saved tracks".into()));
    app
}

fn switch_to_albums(app: &mut SceneApp) {
    assert!(app.engine.tap(900.0, 1200.0));
    let event = app.engine.take_native_request().unwrap();
    app.runtime.send(app.tree.route_native_message(event.payload().to_owned()).unwrap()).unwrap();
    app.pump_until(|app| app.labels().contains(&"Other albums".into()));
}

#[test]
fn neighbouring_tab_covers_are_ready_without_painting_the_hidden_list() {
    let mut app = open_saved_tab();
    for expected in [&[0, 1, 2][..], &[3, 4, 5], &[6]] {
        let requests = album_requests(&mut app);
        assert_eq!(album_rows(&requests), expected);
        assert!(app.engine.screen_images_ready());
        for (_, id) in requests {
            assert_eq!(app.engine.complete_native_image(id, 1, 1, vec![255; 4], None), ImageUpdate::Unchanged);
        }
    }
    assert!(album_requests(&mut app).is_empty());
    assert!(app.engine.scene().images.is_empty());
    switch_to_albums(&mut app);
    assert_eq!(app.engine.scene().images.len(), 7);
    assert!(app.engine.screen_images_ready());
    assert!(album_requests(&mut app).iter().all(|&(row, _)| row >= 7));
}

#[test]
fn a_failed_speculative_cover_can_retry_when_visible() {
    use ink_core::{ResourceError, ResourceErrorKind};
    let mut app = open_saved_tab();
    let requests = album_requests(&mut app);
    assert_eq!(album_rows(&requests), [0, 1, 2]);
    let error = ResourceError::new(ResourceErrorKind::Timeout, "Timeout", true);
    assert!(!app.engine.fail_native(requests[0].1, error));
    assert_eq!(album_rows(&album_requests(&mut app)), [3]);
    switch_to_albums(&mut app);
    let visible = album_rows(&album_requests(&mut app));
    assert!(visible.contains(&0));
    assert!(!visible.contains(&1), "an in-flight cover should be reused");
}
