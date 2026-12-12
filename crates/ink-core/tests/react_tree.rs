use ink_core::{Engine, ReactIcon, ReactTree};
use serde_json::{Value, json};

fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_viewport(1080, 1240);
    engine.set_viewport_scale(1.0);
    engine
}

fn commit(tree: &mut ReactTree, engine: &mut Engine, operations: Value) {
    tree.apply(serde_json::from_value(operations).unwrap(), engine)
        .unwrap();
}

fn labels(engine: &Engine) -> Vec<&str> {
    engine
        .scene()
        .text
        .iter()
        .map(|run| run.text.as_str())
        .collect()
}

fn assert_event(engine: &mut Engine, id: usize, name: &str) {
    let request = engine.take_native_request().expect("missing React event");
    assert_eq!(request.module(), "ink");
    assert_eq!(
        serde_json::from_str::<Value>(request.payload()).unwrap(),
        json!({"type":"event","id":id,"name":name,"args":[]}),
    );
}

#[test]
fn sibling_edits_preserve_layout_order_and_press_targets() {
    let mut engine = engine();
    let mut tree = ReactTree::default();
    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"create","id":1,"type":"Screen","props":{}},
            {"op":"insert","id":1,"parent":0},
            {"op":"create","id":2,"type":"Stack","props":{}},
            {"op":"insert","id":2,"parent":1},
            {"op":"create","id":11,"type":"Text","props":{"text":"Alpha","onPress":true}},
            {"op":"insert","id":11,"parent":2},
            {"op":"create","id":12,"type":"Text","props":{"text":"Bravo","onPress":true}},
            {"op":"insert","id":12,"parent":2},
            {"op":"create","id":13,"type":"Text","props":{"text":"Charlie","onPress":true}},
            {"op":"insert","id":13,"parent":2},
            {"op":"create","id":14,"type":"Text","props":{"text":"Delta","onPress":true}},
            {"op":"insert","id":14,"parent":2},
            {"op":"create","id":15,"type":"Text","props":{"text":"Echo","onPress":true}},
            {"op":"insert","id":15,"parent":2}
        ]),
    );
    assert_eq!(
        labels(&engine),
        ["Alpha", "Bravo", "Charlie", "Delta", "Echo"]
    );

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"remove","id":11,"parent":2},
            {"op":"remove","id":13,"parent":2}
        ]),
    );
    assert_eq!(labels(&engine), ["Bravo", "Delta", "Echo"]);

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"insert","id":12,"parent":2},
            {"op":"insert","id":15,"parent":2,"before":14},
            {"op":"insert","id":15,"parent":2,"before":14},
            {"op":"insert","id":14,"parent":2,"before":14},
            {"op":"create","id":16,"type":"Text","props":{"text":"Foxtrot","onPress":true}},
            {"op":"insert","id":16,"parent":2,"before":15}
        ]),
    );
    assert_eq!(labels(&engine), ["Foxtrot", "Echo", "Delta", "Bravo"]);
    for (i, id) in [16, 15, 14, 12].into_iter().enumerate() {
        let rect = engine.scene().text[i].rect;
        assert!(engine.tap(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0));
        assert_event(&mut engine, id, "onPress");
    }

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"remove","id":12,"parent":2},
            {"op":"remove","id":15,"parent":2},
            {"op":"remove","id":16,"parent":2},
            {"op":"remove","id":14,"parent":2},
            {"op":"create","id":17,"type":"Text","props":{"text":"Golf"}},
            {"op":"insert","id":17,"parent":2}
        ]),
    );
    assert_eq!(labels(&engine), ["Golf"]);
}

#[test]
fn empty_stacks_keep_their_gap_and_can_gain_children_again() {
    let mut engine = engine();
    let mut tree = ReactTree::default();
    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"create","id":1,"type":"Screen","props":{}},
            {"op":"insert","id":1,"parent":0},
            {"op":"create","id":2,"type":"Stack","props":{"gap":12}},
            {"op":"insert","id":2,"parent":1},
            {"op":"create","id":3,"type":"Text","props":{"text":"Before"}},
            {"op":"insert","id":3,"parent":2},
            {"op":"create","id":4,"type":"Stack","props":{}},
            {"op":"insert","id":4,"parent":2},
            {"op":"create","id":5,"type":"Text","props":{"text":"After"}},
            {"op":"insert","id":5,"parent":2},
            {"op":"create","id":6,"type":"Text","props":{"text":"Inside","size":24}},
            {"op":"insert","id":6,"parent":4}
        ]),
    );
    assert_eq!(labels(&engine), ["Before", "Inside", "After"]);
    let after_with_child = engine.scene().text[2].rect;

    commit(
        &mut tree,
        &mut engine,
        json!([{"op":"remove","id":6,"parent":4}]),
    );
    assert_eq!(labels(&engine), ["Before", "After"]);
    let after_empty = engine.scene().text[1].rect;
    assert_eq!(after_empty.y, after_with_child.y - 30.0);

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"create","id":6,"type":"Text","props":{"text":"Inside again","size":24}},
            {"op":"insert","id":6,"parent":4}
        ]),
    );
    assert_eq!(labels(&engine), ["Before", "Inside again", "After"]);
    assert_eq!(engine.scene().text[2].rect, after_with_child);

    commit(
        &mut tree,
        &mut engine,
        json!([{"op":"remove","id":6,"parent":4}, {"op":"remove","id":4,"parent":2}]),
    );
    assert_eq!(labels(&engine), ["Before", "After"]);
    assert_eq!(engine.scene().text[1].rect.y, after_empty.y - 12.0);
}

#[test]
fn a_moved_subtree_survives_its_old_parent_and_releases_descendants_on_removal() {
    let mut engine = engine();
    let mut tree = ReactTree::default();
    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"create","id":1,"type":"Screen","props":{}},
            {"op":"insert","id":1,"parent":0},
            {"op":"create","id":2,"type":"Stack","props":{}},
            {"op":"insert","id":2,"parent":1},
            {"op":"create","id":3,"type":"Stack","props":{}},
            {"op":"insert","id":3,"parent":1},
            {"op":"create","id":4,"type":"Text","props":{"text":"Old parent"}},
            {"op":"insert","id":4,"parent":2},
            {"op":"create","id":5,"type":"Stack","props":{}},
            {"op":"insert","id":5,"parent":2},
            {"op":"create","id":6,"type":"Text","props":{"text":"Nested "}},
            {"op":"insert","id":6,"parent":5},
            {"op":"create","id":7,"type":"#text","props":{"text":"child"}},
            {"op":"insert","id":7,"parent":6},
            {"op":"create","id":8,"type":"Text","props":{"text":"Destination first"}},
            {"op":"insert","id":8,"parent":3},
            {"op":"create","id":9,"type":"Text","props":{"text":"Destination last"}},
            {"op":"insert","id":9,"parent":3}
        ]),
    );
    assert_eq!(
        labels(&engine),
        [
            "Old parent",
            "Nested child",
            "Destination first",
            "Destination last"
        ]
    );

    let invalid = serde_json::from_value(json!([
        {"op":"insert","id":5,"parent":3,"before":4}
    ]))
    .unwrap();
    let error = tree.apply(invalid, &mut engine).unwrap_err();
    assert_eq!(error.to_string(), "invalid React insertion point");

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"insert","id":5,"parent":3,"before":9},
            {"op":"remove","id":2,"parent":1}
        ]),
    );
    assert_eq!(
        labels(&engine),
        ["Destination first", "Nested child", "Destination last"]
    );

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"text","ids":[7],"values":["updated"]}
        ]),
    );
    assert_eq!(
        labels(&engine),
        ["Destination first", "Nested updated", "Destination last"]
    );

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"remove","id":5,"parent":3},
            {"op":"create","id":5,"type":"Stack","props":{}},
            {"op":"create","id":6,"type":"Stack","props":{}},
            {"op":"create","id":7,"type":"Text","props":{"text":"Recreated"}},
            {"op":"insert","id":5,"parent":3},
            {"op":"insert","id":6,"parent":5},
            {"op":"insert","id":7,"parent":6}
        ]),
    );
    assert_eq!(
        labels(&engine),
        ["Destination first", "Destination last", "Recreated"]
    );
}

#[test]
fn icon_loading_preserves_transparent_borders_and_partial_alpha() {
    let mut edges = vec![0; 37 * 5];
    edges[37 + 16] = 3;
    edges[74 + 15] = 255;
    edges[111 + 35] = 1;
    for (width, height, pixels) in [
        (37, 5, edges),
        (5, 4, vec![0; 20]),
        (5, 4, vec![255; 20]),
        (5, 4, vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
    ] {
        let icons = ReactIcon::encode(&[ReactIcon {
            name: "symbol".into(), filled: true, id: 42,
            width, height, pixels: pixels.clone(),
        }]).unwrap();
        let mut tree = ReactTree::with_icons(&icons).unwrap();
        let mut engine = engine();
        commit(&mut tree, &mut engine, json!([
            {"op":"create","id":1,"type":"Screen","props":{}},
            {"op":"create","id":2,"type":"Icon","props":{"name":"filled:symbol"}},
            {"op":"insert","id":2,"parent":1},
            {"op":"insert","id":1,"parent":0}
        ]));
        let run = engine.scene().masks.iter().find(|run| run.mask.id == 42).unwrap();
        assert_eq!(run.mask.raster_pixels().as_ref(), pixels);
    }
}

#[test]
fn moving_tabs_preserves_the_active_slot_and_dispatches_to_the_new_tab_order() {
    let mut engine = engine();
    let icons = ReactIcon::encode(&[ReactIcon {
        name: "tab".into(),
        filled: false,
        id: 1,
        width: 1,
        height: 1,
        pixels: vec![255],
    }])
    .unwrap();
    let mut tree = ReactTree::with_icons(&icons).unwrap();
    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"create","id":1,"type":"Tabs","props":{"active":1}},
            {"op":"insert","id":1,"parent":0},
            {"op":"create","id":2,"type":"Tab","props":{"icon":"tab"}},
            {"op":"insert","id":2,"parent":1},
            {"op":"create","id":3,"type":"Screen","props":{}},
            {"op":"insert","id":3,"parent":2},
            {"op":"create","id":4,"type":"Text","props":{"text":"Home"}},
            {"op":"insert","id":4,"parent":3},
            {"op":"create","id":5,"type":"Tab","props":{"icon":"tab"}},
            {"op":"insert","id":5,"parent":1},
            {"op":"create","id":6,"type":"Screen","props":{}},
            {"op":"insert","id":6,"parent":5},
            {"op":"create","id":7,"type":"Text","props":{"text":"Archive"}},
            {"op":"insert","id":7,"parent":6}
        ]),
    );
    assert_eq!(labels(&engine), ["Archive"]);

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"insert","id":5,"parent":1,"before":2}
        ]),
    );
    assert_eq!(labels(&engine), ["Home"]);
    assert!(engine.tap(180.0, 1200.0));
    assert_event(&mut engine, 5, "onPress");

    commit(
        &mut tree,
        &mut engine,
        json!([
            {"op":"remove","id":2,"parent":1},
            {"op":"update","id":1,"props":{"active":0}}
        ]),
    );
    assert_eq!(labels(&engine), ["Archive"]);
    assert!(!engine.back());
    assert!(engine.take_native_request().is_none());
}
