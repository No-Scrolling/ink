use ink_core::{Engine, ReactTree, Scene};
use serde_json::json;

fn text_scene(strikethrough: bool) -> (Engine, ReactTree) {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut tree = ReactTree::default();
    tree.apply(serde_json::from_value(json!([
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
    ])).unwrap(), &mut engine).unwrap();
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
        serde_json::from_value(json!([
            {"op":"text","ids":[4],"values":["xx"]}
        ]))
        .unwrap(),
        &mut engine,
    )
    .unwrap();
    let line = engine.scene().quads.last().unwrap();
    assert!((line.rect.x - 110.096).abs() < 0.001);
    assert!((line.rect.width - 26.904).abs() < 0.001);
    assert_eq!(line.rect.y, 231.0);
    let count = engine.scene().quads.len();
    tree.apply(serde_json::from_value(json!([
        {"op":"update","id":4,"props":{"text":"xx","width":100,"align":"end","maxLines":1,"size":24,"strikethrough":false}}
    ])).unwrap(), &mut engine).unwrap();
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
        .apply(serde_json::from_value(json!(operations)).unwrap(), &mut engine)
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
        serde_json::from_str::<serde_json::Value>(request.payload()).unwrap(),
        json!({"type":"event", "id":3, "name":"onPress", "args":[]})
    );

    let inline = wrapped_text_scene(json!({"text":"xxxx", "width":100}), &[
        json!({"text":"xxxx", "onPress":true}),
    ]);
    assert_wrapped_lines(&inline, &["xxxx", "xxxx"]);
}
