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
