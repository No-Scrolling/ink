use ink_core::{Engine, ReactTree, Scene};
use serde_json::json;

fn commit(operations: serde_json::Value) -> ink_protocol::ReactCommit {
    let value = ink_protocol::json::parse(&operations.to_string()).unwrap();
    ink_protocol::ReactCommit::from_value(value).unwrap()
}

fn text_scene(strikethrough: bool) -> (Engine, ReactTree) {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut tree = ReactTree::default();
    tree.apply(commit(json!([
        {"op":"create","id":1,"type":"Screen","props":{}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":5,"type":"Stack","props":{"align":"start"}},
        {"op":"insert","id":5,"parent":1},
        {"op":"create","id":2,"type":"Text","props":{"text":"xxxx xxxx xxxx","width":100,"align":"center","strikethrough":strikethrough}},
        {"op":"insert","id":2,"parent":5},
        {"op":"create","id":3,"type":"Text","props":{"text":"xxxx xxxx xxxx","width":100,"align":"end","maxLines":2,"strikethrough":strikethrough}},
        {"op":"insert","id":3,"parent":5},
        {"op":"create","id":4,"type":"Text","props":{"text":"xxxx xxxx xxxx","width":100,"align":"end","maxLines":1,"size":24,"strikethrough":strikethrough}},
        {"op":"insert","id":4,"parent":5}
    ])), &mut engine).unwrap();
    (engine, tree)
}

fn strikes<'a>(plain: &Scene, decorated: &'a Scene) -> Vec<&'a ink_core::Quad> {
    decorated
        .quads
        .iter()
        .filter(|quad| !plain.quads.contains(quad))
        .collect()
}

#[test]
fn strikethrough_follows_wrapped_and_truncated_lines_without_changing_layout() {
    let (plain, _) = text_scene(false);
    let (decorated, _) = text_scene(true);
    let plain = plain.scene();
    let decorated = decorated.scene();
    assert_eq!(plain.text, decorated.text);
    assert_eq!(
        decorated
            .text
            .iter()
            .map(|run| run.text.as_str())
            .collect::<Vec<_>>(),
        ["xxxx", "xxxx", "xxxx", "xxxx", "xxxx…", "xxxx…"]
    );
    let lines = strikes(plain, decorated);
    assert_eq!(lines.len(), 6);
    // Public Sans at scale 1: three wrapped lines, two truncated lines, then a smaller line.
    let expected = [
        (53.370, 37.0, 67.260),
        (53.370, 77.0, 67.260),
        (53.370, 117.0, 67.260),
        (69.740, 157.0, 67.260),
        (46.879, 197.0, 90.121),
        (64.903, 231.0, 72.097),
    ];
    for (line, (x, y, width)) in lines.iter().zip(expected) {
        assert!((line.rect.x - x).abs() < 0.001);
        assert_eq!(line.rect.y, y);
        assert!((line.rect.width - width).abs() < 0.001);
        assert_eq!(line.rect.height, 1.0);
    }
}

#[test]
fn strikethrough_updates_with_fixed_width_text_and_can_be_removed() {
    let (mut engine, mut tree) = text_scene(true);
    tree.apply(
        commit(json!([
            {"op":"text","changes":[4, "xx"]}
        ])),
        &mut engine,
    )
    .unwrap();
    let line = engine.scene().quads.last().unwrap();
    assert!((line.rect.x - 110.096).abs() < 0.001);
    assert!((line.rect.width - 26.904).abs() < 0.001);
    assert_eq!(line.rect.y, 231.0);
    let count = engine.scene().quads.len();
    tree.apply(commit(json!([
        {"op":"update","id":4,"props":{"text":"xx","width":100,"align":"end","maxLines":1,"size":24,"strikethrough":false}}
    ])), &mut engine).unwrap();
    assert_eq!(engine.scene().quads.len(), count - 1);
}

fn wrapped_text_scene(mut props: serde_json::Value, children: &[serde_json::Value]) -> Engine {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    props["align"] = json!("justify");
    let mut operations = vec![
        json!({"op":"create","id":1,"type":"Screen","props":{}}),
        json!({"op":"insert","id":1,"parent":0}),
        json!({"op":"create","id":10,"type":"Stack","props":{"align":"start"}}),
        json!({"op":"insert","id":10,"parent":1}),
        json!({"op":"create","id":2,"type":"Text","props":props}),
        json!({"op":"insert","id":2,"parent":10}),
    ];
    for (index, child) in children.iter().enumerate() {
        let id = index + 3;
        operations.push(json!({"op":"create","id":id,"type":"Text","props":child}));
        operations.push(json!({"op":"insert","id":id,"parent":2}));
    }
    ReactTree::default()
        .apply(commit(json!(operations)), &mut engine)
        .unwrap();
    engine
}

fn assert_wrapped_lines(engine: &Engine, expected: &[&str]) {
    assert_eq!(
        engine.scene().text.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn line_cap_marks_only_actual_overflow() {
    use ink_core::TextAlign::{Justify, Start};

    let fits = wrapped_text_scene(json!({"text":"xxxx xxxx   ", "width":100, "maxLines":2}), &[]);
    assert_wrapped_lines(&fits, &["xxxx", "xxxx"]);
    assert_eq!(fits.scene().text[0].align, Justify);
    assert_eq!(fits.scene().text[1].align, Start);

    let overflows = wrapped_text_scene(json!({"text":"xxxx xxxx xxxx", "width":100, "maxLines":2}), &[]);
    assert_wrapped_lines(&overflows, &["xxxx", "xxxx…"]);
    assert_eq!(overflows.scene().text[0].align, Justify);
    assert_eq!(overflows.scene().text[1].align, Start);

    let zero = wrapped_text_scene(json!({"text":"xxxx xxxx", "width":100, "maxLines":0}), &[]);
    assert_wrapped_lines(&zero, &[]);
}

#[test]
fn hard_newlines_count_even_when_the_next_line_is_empty() {
    let fits = wrapped_text_scene(json!({"text":"xxxx\n\nxxxx", "width":100, "maxLines":3}), &[]);
    assert_wrapped_lines(&fits, &["xxxx", "", "xxxx"]);

    let overflows = wrapped_text_scene(json!({"text":"xxxx\n\nxxxx", "width":100, "maxLines":2}), &[]);
    assert_wrapped_lines(&overflows, &["xxxx", "…"]);

    let trailing = wrapped_text_scene(json!({"text":"xxxx\n", "width":100, "maxLines":1}), &[]);
    assert_wrapped_lines(&trailing, &["xxxx…"]);
}

#[test]
fn wrapping_preserves_logical_rtl_text_and_cjk_breaks() {
    let rtl = wrapped_text_scene(json!({"text":"אבג אבג אבג", "width":90, "maxLines":2}), &[]);
    assert_wrapped_lines(&rtl, &["אבג", "אבג…"]);

    let cjk = wrapped_text_scene(json!({"text":"漢字仮名", "width":55}), &[]);
    assert_wrapped_lines(&cjk, &["漢字", "仮名"]);
}

#[test]
fn forced_wrapping_and_ellipsis_keep_graphemes_intact() {
    let combining = wrapped_text_scene(json!({"text":"e\u{301}e\u{301}e\u{301}", "width":25}), &[]);
    assert_wrapped_lines(&combining, &["e\u{301}", "e\u{301}", "e\u{301}"]);

    let emoji = wrapped_text_scene(json!({"text":"👩‍💻👩‍💻", "width":20}), &[]);
    assert_wrapped_lines(&emoji, &["👩‍💻", "👩‍💻"]);

    let capped = wrapped_text_scene(json!({"text":"👩‍💻👩‍💻", "width":50, "maxLines":1}), &[]);
    assert_wrapped_lines(&capped, &["…"]);
}

#[test]
fn wrapped_inline_link_stays_together_and_tappable() {
    let mut engine = wrapped_text_scene(json!({"text":"xxxx ", "width":120, "maxLines":3}), &[
        json!({"text":"xx xx", "onPress":true}),
        json!({"text":" xxxx"}),
    ]);
    assert_wrapped_lines(&engine, &["xxxx", "xx xx", "xxxx"]);

    let linked_line = &engine.scene().text[1];
    assert!(engine.tap(linked_line.rect.x + 10.0, linked_line.rect.y + 10.0));
    let request = engine.take_native_request().unwrap();
    assert_eq!(request.operation(), "event");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&ink_protocol::json::write(&request.event().unwrap())).unwrap(),
        json!({"type":"event", "id":3, "name":"onPress", "args":[]})
    );

    let inline = wrapped_text_scene(json!({"text":"xxxx", "width":100}), &[
        json!({"text":"xxxx", "onPress":true}),
    ]);
    assert_wrapped_lines(&inline, &["xxxx", "xxxx"]);
}

fn weighted_lines(props: serde_json::Value) -> Vec<(String, ink_core::FontWeight)> {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    ReactTree::default().apply(commit(json!([
        {"op":"create","id":1,"type":"Screen","props":{}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":3,"type":"Stack","props":{"align":"start"}},
        {"op":"insert","id":3,"parent":1},
        {"op":"create","id":2,"type":"Text","props":props},
        {"op":"insert","id":2,"parent":3}
    ])), &mut engine).unwrap();
    engine.scene().text.iter().map(|run| (run.text.to_string(), run.style.weight)).collect()
}

#[test]
fn light_text_is_measured_and_drawn_with_the_light_face() {
    use ink_core::FontWeight::{ExtraLight, Light, Regular};
    // Size 30 at scale 1 lays out Public Sans at 35 px per 2350 units. "1080" advances 4557
    // units in Regular (67.87 px) and 4497 in Light (66.98 px).
    let text = |weight: Option<&str>| {
        let mut props = json!({"text":"1080", "width":67.5, "maxLines":1});
        if let Some(weight) = weight { props["weight"] = json!(weight); }
        weighted_lines(props)
    };
    assert_eq!(text(None), [("10…".to_owned(), Regular)]);
    assert_eq!(text(Some("regular")), [("10…".to_owned(), Regular)]);
    assert_eq!(text(Some("light")), [("1080".to_owned(), Light)]);
    assert_eq!(text(Some("extraLight")), [("1080".to_owned(), ExtraLight)]);

    // Tabular digits take the widest digit of the weight: 1295 units in Regular, 1283 in Light.
    let tabular = |weight: &str| weighted_lines(json!({"text":"1111", "width":76.8, "maxLines":1, "tabularNumbers":true, "weight":weight}));
    assert_eq!(tabular("light"), [("1111".to_owned(), Light)]);
    assert_eq!(tabular("regular")[0].0, "11…");
}

#[test]
fn unknown_text_weights_are_rejected() {
    let mut engine = Engine::new();
    let result = ReactTree::default().apply(commit(json!([
        {"op":"create","id":1,"type":"Text","props":{"text":"x", "weight":"bold"}},
        {"op":"insert","id":1,"parent":0}
    ])), &mut engine);
    assert!(result.unwrap_err().to_string().contains("unsupported text weight bold"));
}

#[test]
fn letter_spacing_widens_measurement_and_truncation() {
    // Size 30 at scale 1 lays out Public Sans 35 px high, 29.79 px per em. 0.03 em adds 0.894 px
    // to each of the four characters of "1080": 67.87 px becomes 71.45 px.
    let lines = |width: f32, spacing: Option<f32>| {
        let mut props = json!({"text":"1080", "width":width, "maxLines":1});
        if let Some(spacing) = spacing { props["letterSpacing"] = json!(spacing); }
        weighted_lines(props).into_iter().map(|(text, _)| text).collect::<Vec<_>>()
    };
    assert_eq!(lines(71.0, None), ["1080"]);
    assert_eq!(lines(71.0, Some(0.03)), ["10…"]);
    assert_eq!(lines(71.6, Some(0.03)), ["1080"]);
}

fn stacked_engine(texts: serde_json::Value) -> Engine {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut operations = vec![
        json!({"op":"create","id":1,"type":"Screen","props":{}}),
        json!({"op":"insert","id":1,"parent":0}),
        json!({"op":"create","id":2,"type":"Stack","props":{"align":"start", "gap":0}}),
        json!({"op":"insert","id":2,"parent":1}),
    ];
    for (index, props) in texts.as_array().unwrap().iter().enumerate() {
        let id = index + 10;
        operations.push(json!({"op":"create","id":id,"type":"Text","props":props}));
        operations.push(json!({"op":"insert","id":id,"parent":2}));
    }
    ReactTree::default().apply(commit(json!(operations)), &mut engine).unwrap();
    engine
}

#[test]
fn line_height_sets_line_spacing_and_the_measured_height() {
    // Size 20 at scale 1: 1.2 em lines are 24 units apart, against Ink's default 25.
    let engine = stacked_engine(json!([
        {"text":"xxxx xxxx xxxx", "size":20, "width":60, "lineHeight":1.2},
        {"text":"after", "size":20}
    ]));
    let runs = &engine.scene().text;
    assert_eq!(runs.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["xxxx", "xxxx", "xxxx", "after"]);
    let top = runs[0].rect.y;
    for (index, run) in runs[..3].iter().enumerate() {
        assert_eq!(run.rect.y - top, 24.0 * index as f32);
        assert_eq!(run.rect.height, 24.0);
    }
    assert_eq!(runs[3].rect.y - top, 72.0, "the next element follows three 24-unit lines");
    assert_eq!(runs[3].rect.height, 25.0);

    let capped = stacked_engine(json!([
        {"text":"xxxx xxxx xxxx", "size":20, "width":60, "lineHeight":1.5, "maxLines":2},
        {"text":"after", "size":20}
    ]));
    let runs = &capped.scene().text;
    assert_eq!(runs.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["xxxx", "xxxx…", "after"]);
    assert_eq!(runs[1].rect.y - runs[0].rect.y, 30.0);
    assert_eq!(runs[2].rect.y - runs[0].rect.y, 60.0);
}

#[test]
fn scrolling_text_moves_only_when_it_overflows() {
    // "1080" is 67.87 units wide at size 30; 0.03 em of letter spacing makes it 71.45.
    let fits = stacked_engine(json!([{"text":"1080", "width":70, "scroll":true, "align":"center"}]));
    assert_eq!(fits.scene().text.len(), 1);
    assert_eq!(fits.scene().text[0].text, "1080", "scrolling text is never truncated");
    assert_eq!(fits.scene().text[0].align, ink_core::TextAlign::Centre);
    assert!(!fits.has_scene_animations());

    let overflows = stacked_engine(json!([{"text":"1080", "width":70, "scroll":true, "align":"center", "letterSpacing":0.03}]));
    let runs = &overflows.scene().text;
    assert_eq!(runs.len(), 2, "a second copy follows the first around the loop");
    assert_eq!((runs[0].text.as_str(), runs[1].text.as_str()), ("1080", "1080"));
    assert_eq!(runs[0].align, ink_core::TextAlign::Start);
    assert!(runs[0].clip.width <= 70.0, "the text is clipped to its box");
    // The copy starts one text width and the 25-unit gap later.
    assert!((runs[1].rect.x - runs[0].rect.x - (71.45 + 25.0)).abs() < 0.01);
    assert!(overflows.has_scene_animations());
    assert!(overflows.next_scene_frame().is_some_and(|delay| delay <= std::time::Duration::from_millis(1250)), "it moves after its rest");

    let wrapped = stacked_engine(json!([{"text":"1080", "width":70, "align":"center", "letterSpacing":0.03}]));
    assert!(!wrapped.has_scene_animations(), "text without scroll wraps instead");
}

#[test]
fn scrolling_text_keeps_moving_after_an_unrelated_update() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut tree = ReactTree::default();
    tree.apply(commit(json!([
        {"op":"create","id":1,"type":"Screen","props":{}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":2,"type":"Stack","props":{"align":"start"}},
        {"op":"insert","id":2,"parent":1},
        {"op":"create","id":3,"type":"Text","props":{"text":"a long now-playing title", "width":70, "scroll":true}},
        {"op":"insert","id":3,"parent":2},
        {"op":"create","id":4,"type":"Text","props":{"text":"one"}},
        {"op":"insert","id":4,"parent":1}
    ])), &mut engine).unwrap();
    assert!(engine.has_scene_animations());
    tree.apply(commit(json!([
        {"op":"update","id":4,"props":{"text":"two", "size":24}}
    ])), &mut engine).unwrap();
    assert!(engine.scene().text.iter().any(|run| run.text == "two"));
    assert!(engine.has_scene_animations(), "relayout must not drop a visible marquee");
}

#[test]
fn scrolling_text_below_the_screen_animates_only_once_scrolled_into_view() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut operations = vec![
        json!({"op":"create","id":1,"type":"Screen","props":{}}),
        json!({"op":"insert","id":1,"parent":0}),
    ];
    // Thirty 40-unit lines with the screen's 47-unit gaps push the label ~2,500 units down:
    // inside layout's overscan but well below the 1,240-unit screen.
    for id in 10..40 {
        operations.push(json!({"op":"create","id":id,"type":"Text","props":{"text":"filler"}}));
        operations.push(json!({"op":"insert","id":id,"parent":1}));
    }
    operations.push(json!({"op":"create","id":3,"type":"Stack","props":{"align":"start"}}));
    operations.push(json!({"op":"insert","id":3,"parent":1}));
    operations.push(json!({"op":"create","id":2,"type":"Text","props":{"text":"a long now-playing title that overflows", "width":70, "scroll":true}}));
    operations.push(json!({"op":"insert","id":2,"parent":3}));
    ReactTree::default().apply(commit(json!(operations)), &mut engine).unwrap();
    let label = engine.scene().text.iter().position(|run| run.text.starts_with("a long")).expect("the label is laid out in the overscan");
    assert!(engine.scene().text[label].rect.y > 1240.0);
    assert_eq!(engine.scene().text[label + 1].text, engine.scene().text[label].text, "the label overflows into a marquee");
    assert!(!engine.has_scene_animations(), "an off-screen marquee must not keep frames coming");
    assert_eq!(engine.next_scene_frame(), None);

    engine.scroll_by(10_000.0);
    assert!(engine.has_scene_animations(), "the marquee resumes once it is on screen");
    assert!(engine.next_scene_frame().is_some_and(|delay| delay <= std::time::Duration::from_millis(1250)), "it moves after its rest");
}

#[test]
fn truncation_measures_the_ellipsis_with_letter_spacing_and_omits_it_when_it_cannot_fit() {
    // 1 em of spacing at size 30 adds 29.79 units around every character, so "…" alone needs
    // more than 40 units, and each digit more than 46.
    let lines = |width: f32| weighted_lines(json!({"text":"1080", "width":width, "maxLines":1, "letterSpacing":1.0}))
        .into_iter().map(|(text, _)| text).collect::<Vec<_>>();
    assert!(lines(40.0).iter().all(|line| line.is_empty()), "no ellipsis wider than the line: {:?}", lines(40.0));
    // "1…" needs 2 × 29.79 + 12.12 + the ellipsis advance; 120 units fits it but not "10…".
    assert_eq!(lines(120.0), ["1…"]);
}
