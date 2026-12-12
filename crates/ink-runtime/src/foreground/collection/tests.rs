use super::*;
use serde_json::json;

fn table() -> Table {
    Table {
        definition: Definition {
            key: "id".into(),
            fields: vec!["title".into()],
        },
        records: Records::default(),
        checked_fields: None,
        bytes: 0,
        selection: None,
        sort_index: None,
    }
}

fn query(search: &str, descending: bool) -> Query {
    Query {
        search: search.into(),
        sort: Some("rank".into()),
        descending,
    }
}

fn reopen(path: &std::path::Path) -> Result<Table> {
    let mut t = table();
    t.records.packed = Some(Arc::new(Packed::restore(path, &t.definition)?.unwrap()));
    Ok(t)
}

fn ids(table: &mut Table, query: Query) -> Result<Vec<String>> {
    let view = table.snapshot(query, &[], || true)?.unwrap();
    Ok((0..view.len())
        .map(|i| view.key(i).unwrap().to_owned())
        .collect())
}

#[test]
fn sorted_search_preserves_ties_and_anchors_across_edits() -> Result<()> {
    let mut t = table();
    t.write(
        vec![
            json!({"id":"z","title":"red","rank":2}),
            json!({"id":"a","title":"blue","rank":1}),
            json!({"id":"b","title":"red","rank":2.0}),
            json!({"id":"c","title":"red","rank":3}),
        ],
        true,
        MAX_BYTES,
    )?;
    let original = t.snapshot(query("", false), &[], || true)?.unwrap();
    assert_eq!(ids(&mut t, query("blue", false))?, ["a"]);
    assert_eq!(ids(&mut t, query("red", true))?, ["c", "z", "b"]);
    let window = Window {
        anchor: Some("b".into()),
        before: 1,
        from_end: false,
    };
    let page: Value =
        serde_json::from_str(&t.page(query("red", true), 0, 2, Some(window), || true)?)?;
    assert_eq!(page["offset"], 1);
    assert_eq!(page["items"][0]["id"], "z");
    // The edited row is outside the current search but affects a wider sort.
    t.write(
        vec![json!({"id":"a","title":"blue","rank":4})],
        false,
        MAX_BYTES,
    )?;
    assert_eq!(ids(&mut t, query("", true))?, ["a", "c", "z", "b"]);
    assert_eq!(ids(&mut t, query("", false))?, ["z", "b", "c", "a"]);
    assert_eq!(original.position("a"), Some(0));
    assert_eq!(original.row(0).unwrap()["rank"], 1);
    t.write(
        vec![json!({"id":"d","title":"red","rank":0})],
        true,
        MAX_BYTES,
    )?;
    assert_eq!(ids(&mut t, query("", false))?, ["d", "z", "b", "c", "a"]);
    t.remove(&HashSet::from(["z".into()]));
    assert_eq!(ids(&mut t, query("", true))?, ["a", "c", "b", "d"]);
    Ok(())
}

#[test]
fn widening_a_filtered_sort_still_validates_excluded_rows() -> Result<()> {
    let mut t = table();
    t.write(
        vec![
            json!({"id":"x","title":"red","rank":"high"}),
            json!({"id":"y","title":"blue","rank":1}),
        ],
        true,
        MAX_BYTES,
    )?;
    assert_eq!(ids(&mut t, query("red", false))?, ["x"]);
    assert!(
        ids(&mut t, query("", false))
            .unwrap_err()
            .to_string()
            .contains("Inconsistent sort")
    );
    Ok(())
}

#[test]
fn resave_preserves_old_readers_and_reindexes_moved_keys() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("ink-resave-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("saved.inkcol");
    let mut source = table();
    source.write(
        vec![
            json!({"id":"z","title":"old","rank":1}),
            json!({"id":"a","title":"kept","rank":2}),
            json!({"id":"m","title":"kept","rank":3}),
        ],
        true,
        MAX_BYTES,
    )?;
    source.save(&path, || true)?;
    let old = reopen(&path)?;
    let mut editor = reopen(&path)?;
    editor.write(
        vec![json!({"id":"z","title":"a longer title","rank":4,"extra":[1,2]})],
        false,
        MAX_BYTES,
    )?;
    let draft = dir.join("collection.partial");
    assert!(editor.save(&path, || !draft.exists()).is_err());
    assert_eq!(reopen(&path)?.records.value(0).unwrap()["title"], "old");
    editor.save(&path, || true)?;
    assert_eq!(old.records.value(0).unwrap()["title"], "old");
    let mut saved = reopen(&path)?;
    let by_key = |descending| Query {
        sort: Some("id".into()),
        ..query("", descending)
    };
    assert_eq!(ids(&mut saved, by_key(false))?, ["a", "m", "z"]);
    let reversed = saved.snapshot(by_key(true), &[], || true)?.unwrap();
    assert_eq!(reversed.position("z"), Some(0));
    assert_eq!(reversed.key(2), Some("a"));
    assert_eq!(reversed.key(3), None);
    assert_eq!(reversed.position("absent"), None);
    let window = Window {
        anchor: Some("m".into()),
        before: 0,
        from_end: false,
    };
    let page: Value =
        serde_json::from_str(&saved.page(by_key(true), 0, 1, Some(window), || true)?)?;
    assert_eq!(page["items"][0]["id"], "m");
    assert_eq!(page["offset"], 1);
    assert_eq!(saved.records.position("z"), Some(0));
    assert_eq!(saved.records.value(0).unwrap()["extra"], json!([1, 2]));
    assert_eq!(ids(&mut saved, query("longer", false))?, ["z"]);
    assert_eq!(ids(&mut saved, query("", false))?, ["a", "m", "z"]);
    saved.remove(&HashSet::from(["z".into()]));
    saved.write(
        vec![json!({"id":"z","title":"last","rank":0})],
        true,
        MAX_BYTES,
    )?;
    assert_eq!(ids(&mut saved, by_key(true))?, ["z", "m", "a"]);
    assert_eq!(reversed.row(0).unwrap()["title"], "a longer title");
    saved.save(&path, || true)?;
    let moved = reopen(&path)?;
    for (i, key) in ["a", "m", "z"].iter().enumerate() {
        assert_eq!(moved.records.position(key), Some(i));
        assert_eq!(moved.records.value(i).unwrap()["id"], *key);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
#[ignore = "builds a million-row catalogue for a release benchmark"]
fn million_row_key_page() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("ink-key-page-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("million.inkcol");
    let mut source = table();
    // Spread neighbouring keys across the file. Build the fixture outside
    // the import budget, then measure the real saved-file reader.
    let mut encoded = Vec::new();
    for i in 0..1_000_000u64 {
        let id = format!("{:06}", i * 7919 % 1_000_000);
        let (key, row) = source
            .definition
            .record(json!({"id": id, "title": "record"}), &mut encoded)?;
        source.records.push(key, row);
    }
    source.save(&path, || true)?;
    drop(source);
    for descending in [false, true].repeat(3) {
        let mut reader = reopen(&path)?;
        let by_key = Query {
            sort: Some("id".into()),
            ..query("", descending)
        };
        let start = std::time::Instant::now();
        let page = reader.page(by_key, 800_000, 20, None, || true)?;
        let duration = start.elapsed();
        let data: Value = serde_json::from_str(&page)?;
        assert_eq!(data["total"], 1_000_000);
        assert_eq!(
            data["items"][0]["id"],
            if descending { "199999" } else { "800000" }
        );
        assert_eq!(
            data["items"][19]["id"],
            if descending { "199980" } else { "800019" }
        );
        eprintln!("Key page (descending={descending}) {duration:?}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
