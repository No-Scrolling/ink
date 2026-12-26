use ink_core::{Engine, IconShape, ReactIcon, ReactTree};
use serde_json::{Value, json};

/// Lays out `tree` (nested [type, props, children] triples under a root) and returns the text
/// runs' rectangles, so layouts with and without gesture handlers can be compared.
fn commit(operations: Value) -> ink_protocol::ReactCommit {
    let value = ink_protocol::json::parse(&operations.to_string()).unwrap();
    ink_protocol::ReactCommit::from_value(value).unwrap()
}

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
    ReactTree::default().apply(commit(json!(operations)), &mut engine).unwrap();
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
fn a_long_press_on_a_stack_does_not_also_press() {
    let case = json!(["Stack", {"id":"target", "justify":"center", "align":"center"}, [text("middle")]]);
    let (mut engine, _) = layout(with_gestures(&case, "target"));
    // A root stack fills the window, so empty space far from the label belongs to it.
    let (x, y) = (900.0, 100.0);
    engine.pointer_down(1, x, y);
    assert!(engine.pointer_long_press(1, x, y).activated, "a hold in empty space is a long press");
    let request = engine.take_native_request().unwrap();
    assert_eq!(request.event().unwrap()["name"].as_str(), Some("onLongPress"));
    engine.pointer_up(1, x, y);
    assert!(engine.take_native_request().is_none(), "a long press does not also press");
}

#[test]
fn a_long_press_in_the_back_swipe_edge_reaches_the_stack() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    // A navigator that can go back claims the left edge for its back swipe.
    let back = ReactIcon { name: "arrow_back_ios".into(), filled: false, shape: IconShape::new(1, &[]).unwrap() };
    let mut tree = ReactTree::with_icons(&ReactIcon::encode(&[back]).unwrap()).unwrap();
    tree.apply(commit(json!([
        {"op":"create","id":1,"type":"Navigator","props":{"onBack":true}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":2,"type":"Stack","props":{"onLongPress":true}},
        {"op":"insert","id":2,"parent":1},
        {"op":"create","id":3,"type":"Text","props":{"text":"page"}},
        {"op":"insert","id":3,"parent":2},
    ])), &mut engine).unwrap();
    let (x, y) = (10.0, 600.0);
    engine.pointer_down(1, x, y);
    assert!(engine.pointer_long_press(1, x, y).activated, "a hold at the left edge is a long press");
    let request = engine.take_native_request().unwrap();
    assert_eq!(request.event().unwrap()["name"].as_str(), Some("onLongPress"));
}

#[test]
fn a_screen_without_back_ignores_every_way_to_leave_it() {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    let back = ReactIcon { name: "arrow_back_ios".into(), filled: false, shape: IconShape::new(1, &[]).unwrap() };
    let mut tree = ReactTree::with_icons(&ReactIcon::encode(&[back]).unwrap()).unwrap();
    tree.apply(commit(json!([
        {"op":"create","id":1,"type":"Navigator","props":{"onBack":true}},
        {"op":"insert","id":1,"parent":0},
        {"op":"create","id":2,"type":"Screen","props":{"back":false}},
        {"op":"insert","id":2,"parent":1},
        {"op":"create","id":3,"type":"Text","props":{"text":"page"}},
        {"op":"insert","id":3,"parent":2},
    ])), &mut engine).unwrap();
    // Presses the header button, swipes from the left edge and presses hardware Back, and returns what the app hears.
    fn leave(engine: &mut Engine) -> Vec<bool> {
        engine.pointer_down(1, 30.0, 30.0);
        engine.pointer_up(1, 30.0, 30.0);
        let pressed = engine.take_native_request().is_some();
        engine.pointer_down(2, 5.0, 600.0);
        engine.pointer_move(2, 300.0, 600.0);
        engine.pointer_move(2, 700.0, 600.0);
        engine.pointer_up(2, 700.0, 600.0);
        let swiped = engine.take_native_request().is_some();
        assert!(engine.back(), "hardware Back never closes the app here");
        vec![pressed, swiped, engine.take_native_request().is_some()]
    }
    let top = engine.scene().text[0].rect.y;
    assert_eq!(leave(&mut engine), [false; 3]);

    tree.apply(commit(json!([{"op":"update","id":2,"props":{"back":true}}])), &mut engine).unwrap();
    assert!(engine.scene().text[0].rect.y > top, "only a header with a Back button takes space");
    assert_eq!(leave(&mut engine), [true; 3]);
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
    assert_eq!(request.event().unwrap()["name"].as_str(), Some("onLongPress"));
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

#[test]
fn each_large_action_has_its_own_place_and_fits_the_screen() {
    let screen = |labels: &[&str]| {
        let (mut engine, _) = layout(json!(["Screen", {"footerItems":labels, "onFooter0":true, "onFooter2":true, "onFooter4":true}, [text("page")]]));
        // The Light Phone III draws three pixels for each unit.
        engine.set_viewport_scale(3.0);
        let runs: Vec<_> = engine.scene().text.iter().filter(|run| run.text != "page")
            .map(|run| [run.rect.x, run.rect.y, run.rect.width, run.rect.height]).collect();
        (engine, runs)
    };
    let (_, pair) = screen(&["SNOOZE", "STOP"]);
    assert_eq!(pair[0][1], pair[1][1], "two short actions share a row");
    let (_, long) = screen(&["REMIND ME TOMORROW", "MARK AS DONE"]);
    assert!(long[0][1] < long[1][1], "two long actions stack");

    let (mut engine, actions) = screen(&["ONE", "TWO", "THREE", "FOUR", "A LABEL TOO LONG FOR ONE LINE AT ANY READABLE SIZE"]);
    assert_eq!(actions.len(), 5, "each takes one line");
    assert!(actions.iter().all(|[x, y, width, height]| *x >= 0.0 && x + width <= 1080.0 && y + height <= 1240.0));
    for (index, [x, y, width, height]) in actions.iter().enumerate() {
        let (x, y) = (x + width / 2.0, y + height / 2.0);
        engine.pointer_down(1, x, y);
        engine.pointer_up(1, x, y);
        let heard = engine.take_native_request().and_then(|request| request.event().map(|event| event["name"].as_str().unwrap().to_owned()));
        // The second and fourth are disabled.
        assert_eq!(heard, (index % 2 == 0).then(|| format!("onFooter{index}")));
    }
}
