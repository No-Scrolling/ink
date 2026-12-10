use ink_core::{Engine, ReactTree};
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
