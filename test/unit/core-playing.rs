use super::*;

macro_rules! json {
    ($($json:tt)+) => { ink_protocol::json::parse(&serde_json::json!($($json)+).to_string()).unwrap() };
}

#[test]
fn native_clock_updates_time_speed_pause_and_seek_without_a_commit() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    let mut tree = ReactTree::default();
    tree.apply(ReactCommit(vec![
        Operation::Create { id: 1, r#type: HostKind::Screen, props: Props::new() },
        Operation::Create { id: 2, r#type: HostKind::PlayingProgress, props: json!({
            "position":0,"duration":120,"playing":false,"showTimes":true,"clock":7,"onSeek":true
        }).as_object().unwrap().clone().into() },
        Operation::Insert { id:2,parent:1,before:None }, Operation::Insert { id:1,parent:0,before:None },
    ]), &mut engine).unwrap();
    assert!(engine.update_playback_clock(7, 10.0, 120.0, true, 2.0));
    engine
        .playback_progress
        .get_mut(&NodeIdentity(2))
        .unwrap()
        .started = std::time::Instant::now() - std::time::Duration::from_secs(3);
    engine.animate_scene();
    assert!(engine.scene.text.iter().any(|run| run.text == "0:16"));
    engine.update_playback_clock(7, 35.0, 120.0, false, 1.0);
    engine.animate_scene();
    assert!(engine.scene.text.iter().any(|run| run.text == "0:35"));
    assert!(!engine.playback_progress[&NodeIdentity(2)].animating());
    engine.update_playback_clock(7, 9.0, 200.0, false, 1.0);
    engine.animate_scene();
    assert!(engine.scene.text.iter().any(|run| run.text == "3:20"));
    assert!(engine.scene.text.iter().any(|run| run.text == "0:09"));
    engine.remove_playback_clock(7);
    assert!(engine.playback_clocks.is_empty());
}

#[test]
fn playing_progress_moves_and_waits_by_whole_pixels() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    let mut tree = ReactTree::default();
    tree.apply(ReactCommit(vec![
        Operation::Create { id: 1, r#type: HostKind::Screen, props: Props::new() },
        Operation::Create { id: 2, r#type: HostKind::PlayingProgress, props: json!({
            "position":0,"duration":186,"playing":false,"showTimes":true,"clock":7,"onSeek":true
        }).as_object().unwrap().clone().into() },
        Operation::Insert { id:2,parent:1,before:None }, Operation::Insert { id:1,parent:0,before:None },
    ]), &mut engine).unwrap();
    assert!(engine.update_playback_clock(7, 10.0, 186.0, true, 1.0));
    engine.animate_scene();
    let progress = &engine.playback_progress[&NodeIdentity(2)];
    let bar = progress.quad;
    let track = engine.scene.quads[bar - 1].rect;
    let step = 186.0 / track.width;
    let delay = engine.next_scene_frame().unwrap();
    assert!(delay > std::time::Duration::ZERO && delay.as_secs_f32() <= step + 0.002);
    assert!(!engine.update_playback_clock(7, 10.05, 186.0, true, 1.0));
    assert!(engine.update_playback_clock(7, 60.0, 186.0, true, 1.0));
    for seconds in [60.0, 60.1, 186.0] {
        assert!(engine.update_playback_clock(7, seconds, 186.0, false, 1.0));
        engine.animate_scene();
        let bar = engine.scene.quads[bar].rect;
        assert_eq!(bar.x, track.x);
        assert_eq!(bar.x + bar.width, (track.x + track.width * seconds / 186.0).floor());
    }
    assert_eq!(engine.next_scene_frame(), None);
}

#[test]
fn playback_times_are_not_layout_dimensions() {
    for (milliseconds, seconds) in [(213_000, 213.0), (180_000_000, 180_000.0), (0, 0.0)] {
        let props = Props::from_iter([(prop!("duration"), json!(milliseconds))]);
        assert_eq!(
            playback_seconds(&props, prop!("duration"), 1000.0).unwrap(),
            seconds
        );
    }
    for value in [json!(-1), Json::Null, json!("213000"), json!(f64::MAX)] {
        let props = Props::from_iter([(prop!("duration"), value)]);
        assert!(playback_seconds(&props, prop!("duration"), 1000.0).is_err());
    }
}

fn playing_props(props: Json) -> Props {
    let mut props = props.as_object().unwrap().clone();
    for (key, value) in json!({
        "title": "NTS 1", "artists": [{ "name": "Live now" }], "position": 600_000, "duration": 3_600_000,
        "playing": true, "onPlayPause": true, "pauseIcon": "filled:pause", "playIcon": "filled:play_arrow",
    }).as_object().unwrap().iter() {
        if props.get(key).is_none() {
            props.insert(key.clone(), value.clone());
        }
    }
    props.into()
}

fn mount_playing_screen(props: Json) -> (ReactTree, Engine) {
    let square = [[0, 0], [1, 0], [1, 1], [0, 1]].map(crate::IconSegment::Line);
    let shape = crate::IconShape::new(1, &[crate::IconStep::Path { even_odd: false, value: 255, alpha: 255, segments: square.into() }]).unwrap();
    let icon = |name: &str| crate::ReactIcon { name: name.into(), filled: true, shape: shape.clone() };
    let icons = crate::ReactIcon::encode(&["pause", "play_arrow", "skip_previous", "skip_next"].map(icon)).unwrap();
    let mut tree = ReactTree::with_icons(&icons).unwrap();
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    tree.apply(ReactCommit(vec![
        Operation::Create { id: 1, r#type: HostKind::PlayingScreen, props: playing_props(props) },
        Operation::Insert { id: 1, parent: 0, before: None },
    ]), &mut engine).unwrap();
    engine.animate_scene();
    (tree, engine)
}

fn playing_screen(props: Json) -> Engine {
    mount_playing_screen(props).1
}

fn load_next_image(engine: &mut Engine) {
    let request = std::iter::from_fn(|| engine.take_native_request()).last().expect("an image request");
    engine.complete_native_image(request.id(), 1, 1, vec![255; 4], None);
}

fn pressed_events(engine: &Engine) -> Vec<(Prop, crate::Rect)> {
    engine.hit_regions.iter().filter_map(|region| match &region.action {
        Action::Event(event) => Some((event.name, region.rect)),
        _ => None,
    }).collect()
}

fn has_text(engine: &Engine, text: &str) -> bool {
    engine.scene.text.iter().any(|run| run.text == text)
}

#[test]
fn playing_screen_shows_fixed_progress_labels() {
    let engine = playing_screen(json!({ "progress": ["14:00", "15:00"], "onSeek": true }));
    assert!(has_text(&engine, "14:00") && has_text(&engine, "15:00"));
    assert!(!has_text(&engine, "10:00") && !has_text(&engine, "60:00"));
    assert!(engine.hit_regions.iter().any(|region| matches!(region.action, Action::Seek { .. })), "labels do not change seeking");
}

#[test]
fn playing_screen_progress_is_read_only_without_seek() {
    let engine = playing_screen(json!({}));
    assert!(has_text(&engine, "10:00"));
    assert!(!engine.hit_regions.iter().any(|region| matches!(region.action, Action::Seek { .. })));
}

#[test]
fn playing_screen_hides_progress_and_transport_controls() {
    let engine = playing_screen(json!({ "progress": false }));
    assert!(!has_text(&engine, "10:00") && !has_text(&engine, "60:00"));
    assert!(!engine.hit_regions.iter().any(|region| matches!(region.action, Action::Seek { .. })));
    let events = pressed_events(&engine);
    assert_eq!(events.iter().map(|(name, _)| *name).collect::<Vec<_>>(), [prop!("onPlayPause")]);
    let (_, play) = events[0];
    assert!((play.x + play.width / 2.0 - 540.0).abs() < 1.0, "play and pause stay centred");
    let with_bar = playing_screen(json!({ "progress": ["14:00", "15:00"] }));
    assert_eq!(pressed_events(&with_bar)[0].1.y, play.y, "hiding the bar keeps play and pause in place");
}

#[test]
fn playing_screen_shows_elapsed_and_total_times_by_default() {
    let engine = playing_screen(json!({ "onSeek": true, "previousIcon": "filled:skip_previous", "nextIcon": "filled:skip_next" }));
    assert!(has_text(&engine, "10:00") && has_text(&engine, "60:00"));
    assert!(engine.hit_regions.iter().any(|region| matches!(region.action, Action::Seek { .. })));
}

#[test]
fn a_changed_cover_holds_the_frame_until_it_loads() {
    let (mut tree, mut engine) = mount_playing_screen(json!({ "image": "https://example.com/a.png", "title": "Station A" }));
    load_next_image(&mut engine);
    assert!(engine.screen_images_ready());
    tree.apply(ReactCommit(vec![Operation::Update { id: 1, props: playing_props(json!({
        "image": "https://example.com/b.png", "title": "Station B", "artists": [{ "name": "Show B" }],
    })) }]), &mut engine).unwrap();
    assert!(!engine.screen_images_ready(), "the last frame stays while the new cover loads");
    load_next_image(&mut engine);
    assert!(engine.screen_images_ready());
    assert!(has_text(&engine, "Station B") && has_text(&engine, "Show B"));
}

#[test]
fn a_slow_cover_holds_the_frame_only_once() {
    let (mut tree, mut engine) = mount_playing_screen(json!({ "image": "https://example.com/a.png" }));
    load_next_image(&mut engine);
    let update = |position: u64| ReactCommit(vec![Operation::Update { id: 1, props: playing_props(json!({
        "image": "https://example.com/b.png", "position": position,
    })) }]);
    tree.apply(update(600_000), &mut engine).unwrap();
    assert!(!engine.screen_images_ready());
    for started in engine.image_screens.values_mut().flatten() {
        *started -= std::time::Duration::from_secs(2);
    }
    assert!(engine.screen_images_ready(), "the wait ends after a second");
    tree.apply(update(601_000), &mut engine).unwrap();
    assert!(engine.screen_images_ready(), "later updates do not wait again for the same cover");
}

#[test]
fn returning_to_a_slow_cover_holds_the_frame_again() {
    let (mut tree, mut engine) = mount_playing_screen(json!({ "image": "https://example.com/a.png" }));
    load_next_image(&mut engine);
    let show = |tree: &mut ReactTree, engine: &mut Engine, image: &str| {
        tree.apply(ReactCommit(vec![Operation::Update { id: 1, props: playing_props(json!({ "image": image })) }]), engine).unwrap();
    };
    show(&mut tree, &mut engine, "https://example.com/b.png");
    assert!(!engine.screen_images_ready());
    show(&mut tree, &mut engine, "https://example.com/a.png");
    assert!(engine.screen_images_ready(), "a loaded cover shows straight away");
    show(&mut tree, &mut engine, "https://example.com/b.png");
    assert!(!engine.screen_images_ready(), "the still-loading cover holds the frame again");
}

#[test]
fn a_long_title_asks_for_no_frames_while_it_rests_at_its_start() {
    let mut engine = playing_screen(json!({ "playing": false, "title": "A title much too long for the width of this screen, so that it has to move along" }));
    let rest = engine.next_scene_frame().unwrap();
    assert!(rest > std::time::Duration::from_secs(1) && rest <= std::time::Duration::from_millis(1250));
    assert!(!engine.animate_scene());
    engine.marquees.values_mut().next().unwrap().started -= rest;
    assert_eq!(engine.next_scene_frame(), Some(std::time::Duration::ZERO));
    engine.marquees.values_mut().next().unwrap().started -= std::time::Duration::from_secs(1);
    assert!(engine.animate_scene());
}
