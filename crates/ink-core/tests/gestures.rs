use ink_core::{Engine, ReactIcon, ReactTree};
use serde_json::{Value, json};

/// Lays out `tree` (nested [type, props, children] triples under a root) and returns the text
/// runs' rectangles, so layouts with and without gesture handlers can be compared.
fn layout(root: Value) -> (Engine, Vec<(String, [f32; 4])>) {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let mut operations = Vec::new();
    let mut next = 1;
    fn add(node: &Value, parent: usize, next: &mut usize, operations: &mut Vec<Value>) {
        let id = *next;
        *next += 1;
        operations.push(json!({"op":"create","id":id,"type":node[0],"props":node[1]}));
        operations.push(json!({"op":"insert","id":id,"parent":parent}));
        for child in node[2].as_array().into_iter().flatten() { add(child, id, next, operations); }
    }
    add(&root, 0, &mut next, &mut operations);
    ReactTree::default().apply(serde_json::from_value(json!(operations)).unwrap(), &mut engine).unwrap();
    let runs = engine.scene().text.iter()
        .map(|run| (run.text.to_string(), [run.rect.x, run.rect.y, run.rect.width, run.rect.height]))
        .collect();
    (engine, runs)
}

fn with_gestures(node: &Value, target: &str) -> Value {
    let mut node = node.clone();
    if node[1].get("id").and_then(Value::as_str) == Some(target) {
        for handler in ["onSwipe", "onDoubleTap", "onLongPress", "onPress"] { node[1][handler] = json!(true); }
    }
    if let Some(children) = node[2].as_array_mut() {
        for child in children { *child = with_gestures(child, target); }
    }
    node
}

fn text(label: &str) -> Value { json!(["Text", {"text": label}, []]) }

#[test]
fn a_drag_includes_the_distance_between_the_last_move_and_lift() {
    let rows = vec![text("Album"); 80];
    let (mut engine, _) = layout(json!(["Screen", {}, rows]));
    engine.pointer_down(1, 540.0, 900.0);
    assert!(engine.pointer_move(1, 540.0, 800.0).changed);
    let before_lift = engine.scene().scroll_offset;
    let lift = engine.pointer_up(1, 540.0, 762.0);
    assert_eq!(engine.scene().scroll_offset, before_lift + 38.0);
    assert!(lift.changed && !lift.activated);
}

#[test]
fn a_long_press_on_a_stack_does_not_also_press() {
    let case = json!(["Stack", {"id":"target", "justify":"center", "align":"center"}, [text("middle")]]);
    let (mut engine, _) = layout(with_gestures(&case, "target"));
    // A root stack fills the window, so empty space far from the label belongs to it.
    let (x, y) = (900.0, 100.0);
    engine.pointer_down(1, x, y);
    assert!(engine.pointer_long_press(1, x, y).activated, "a hold in empty space is a long press");
    let request = engine.take_native_request().unwrap();
    assert!(request.payload().contains("\"onLongPress\""), "{}", request.payload());
    engine.pointer_up(1, x, y);
    assert!(engine.take_native_request().is_none(), "a long press does not also press");
}

#[test]
fn a_long_press_in_the_back_swipe_edge_reaches_the_stack() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    // A navigator that can go back claims the left edge for its back swipe.
    let back = ReactIcon { name: "arrow_back_ios".into(), filled: false, id: 1, width: 1, height: 1, pixels: vec![255] };
    let mut tree = ReactTree::with_icons(&ReactIcon::encode(&[back]).unwrap()).unwrap();
    tree.apply(serde_json::from_value(json!([
        {"op":"create","id":1,"type":"Navigator","props":{"onBack":true}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":2,"type":"Stack","props":{"onLongPress":true}},
        {"op":"insert","id":2,"parent":1},
        {"op":"create","id":3,"type":"Text","props":{"text":"page"}},
        {"op":"insert","id":3,"parent":2},
    ])).unwrap(), &mut engine).unwrap();
    let (x, y) = (10.0, 600.0);
    engine.pointer_down(1, x, y);
    assert!(engine.pointer_long_press(1, x, y).activated, "a hold at the left edge is a long press");
    let request = engine.take_native_request().unwrap();
    assert!(request.payload().contains("\"onLongPress\""), "{}", request.payload());
}

#[test]
fn a_long_press_follows_the_stacks_haptic_setting() {
    for haptic in [true, false] {
        let (mut engine, _) = layout(json!(["Stack", {"haptic":haptic, "onLongPress":true}, [text("page")]]));
        engine.pointer_down(1, 900.0, 100.0);
        let outcome = engine.pointer_long_press(1, 900.0, 100.0);
        assert!(outcome.activated);
        assert_eq!(outcome.haptic, haptic, "haptic={haptic}");
    }
}

#[test]
fn gesture_handlers_never_change_layout() {
    let cases = [
        // A Screen's only child that pins its last item to the bottom.
        json!(["Screen", {}, [["Stack", {"id":"target", "justify":"space-between"}, [text("top"), text("bottom")]]]]),
        // A stack stretched across its parent, centring its content.
        json!(["Stack", {"align":"stretch"}, [["Stack", {"id":"target", "align":"center"}, [text("centred")]]]]),
        // A vertical stack sharing a row with other text.
        json!(["Screen", {}, [["Stack", {"axis":"horizontal"}, [
            ["Stack", {"id":"target"}, [text("a label long enough that the row must shrink it to fit")]],
            text("beside"),
        ]]]]),
        // A root stack, as overlays use.
        json!(["Stack", {"id":"target", "justify":"center", "align":"center"}, [text("middle")]]),
    ];
    for case in cases {
        let (_, plain) = layout(case.clone());
        let (_, gestures) = layout(with_gestures(&case, "target"));
        assert_eq!(gestures, plain, "{case}");
    }
}

#[test]
fn a_stretched_stack_takes_swipes_and_long_presses_across_its_whole_width() {
    let case = json!(["Screen", {}, [["Stack", {"id":"target", "justify":"space-between"}, [text("top"), text("bottom")]]]]);
    let (mut engine, runs) = layout(with_gestures(&case, "target"));
    let bottom = runs.iter().find(|(text, _)| text == "bottom").unwrap().1;
    assert!(bottom[1] > 1000.0, "space-between reaches the bottom of the screen");
    // Empty space far from both labels belongs to the stack.
    let (x, y) = (900.0, 600.0);
    engine.pointer_down(1, x, y);
    assert!(engine.pointer_long_press(1, x, y).activated, "a hold in empty space is a long press");
    let request = engine.take_native_request().unwrap();
    assert!(request.payload().contains("\"onLongPress\""), "{}", request.payload());
    engine.pointer_up(1, x, y);
    assert!(engine.take_native_request().is_none(), "a long press does not also press");
}

#[test]
fn swipes_never_vibrate_but_presses_still_do() {
    let case = json!(["Stack", {"id":"target"}, [text("page")]]);
    let (mut engine, _) = layout(with_gestures(&case, "target"));
    engine.pointer_down(1, 800.0, 600.0);
    engine.pointer_move(1, 600.0, 600.0);
    let swipe = engine.pointer_up(1, 500.0, 600.0);
    assert!(swipe.activated, "the swipe reaches onSwipe");
    assert!(!swipe.haptic, "a page swipe gives no haptic");
    while engine.take_native_request().is_some() {}

    engine.pointer_down(2, 800.0, 600.0);
    let tap = engine.pointer_up(2, 800.0, 600.0);
    assert!(tap.activated && tap.haptic, "a press keeps its haptic");
}
