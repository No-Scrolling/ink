use super::*;
use ink_protocol::CollectionRows;
use crate::list::{ListEdit, ListRows, ListSplice, NativeOrder, RowVersion};

const MAX_ROWS: usize = 100_000;

#[derive(Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Template {
    id: usize,
    #[serde(rename = "type")]
    kind: HostKind,
    props: Map<String, Json>,
    children: Vec<Template>,
    #[serde(skip)]
    update: RowUpdate,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum RowUpdate {
    #[default]
    Static,
    Text,
    Props,
}

impl Template {
    // Constant layout and styling are applied once when a row mounts.
    fn plan(&mut self) {
        for (name, value) in &self.props {
            if !value.is_object() { continue; }
            if name == "text" && matches!(self.kind, HostKind::Text | HostKind::RawText) {
                self.update = RowUpdate::Text;
            } else {
                self.update = RowUpdate::Props;
                break;
            }
        }
        for child in &mut self.children { child.plan(); }
    }
}

#[derive(Clone)]
pub(super) struct RowEvent {
    target: usize,
    key: String,
    list: Option<usize>,
}

#[derive(Clone)]
struct Row {
    root: usize,
    index: usize,
    nodes: Vec<usize>,
    item: Arc<Json>,
    revision: u64,
}

#[derive(Clone)]
pub(super) struct NativeList {
    template: Template,
    event_list: Option<usize>,
    indexed_events: bool,
    items: FxHashMap<Arc<str>, Arc<Json>>,
    order: NativeOrder,
    collection: Option<Arc<dyn CollectionRows>>,
    legacy_positions: Option<FxHashMap<Arc<str>, usize>>,
    revision: u64,
    start: usize,
    rows: FxHashMap<String, Row>,
    gap: f32,
    follow_end: bool,
}

#[derive(Default)]
struct NativeListBatch {
    last_update: usize,
    window: Option<WindowAnchor>,
}

struct WindowAnchor {
    start: usize,
    leading_rows: usize,
    key: Option<Arc<str>>,
    index: Option<usize>,
}

impl NativeList {
    pub(super) fn is_media_grid(&self) -> bool {
        self.template.kind == HostKind::MediaGridRow
    }

    fn len(&self) -> usize {
        self.collection.as_ref().map_or_else(|| self.order.len(), |view| view.len())
    }

    fn key(&self, index: usize) -> Option<&str> {
        match &self.collection {
            Some(view) => view.key(index),
            None => self.order.get(index).map(|row| &*row.key),
        }
    }

    fn rebuild(
        &mut self,
        props: &Map<String, Json>,
        key_field: &str,
        anchor_key: Option<&str>,
    ) -> Result<Option<usize>> {
        let mut changes = FxHashMap::default();
        let keys = if let Some(data) = props.get("items") {
            let data = data
                .as_array()
                .context("NativeList requires an items array")?;
            ensure!(data.len() <= MAX_ROWS, "native list is too large");
            data.iter()
                .map(|item| {
                    let key = item_key(item, key_field)?;
                    ensure!(
                        changes.insert(key, item).is_none(),
                        "native list keys must be unique"
                    );
                    Ok(key)
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            let keys = props["itemKeys"]
                .as_array()
                .context("NativeList requires an itemKeys array")?;
            ensure!(keys.len() <= MAX_ROWS, "native list is too large");
            for item in item_changes(props)? {
                ensure!(
                    changes.insert(item_key(item, key_field)?, item).is_none(),
                    "duplicate native list patch key"
                );
            }
            keys.iter()
                .map(|key| key.as_str().context("native list keys must be strings"))
                .collect::<Result<Vec<_>>>()?
        };
        let previous: FxHashMap<_, _> = self.order.iter().map(|row| (&*row.key, row)).collect();
        let revision = self.revision + 1;
        let mut anchor = None;
        let mut items = FxHashMap::with_capacity_and_hasher(keys.len(), Default::default());
        let mut order = Vec::with_capacity(keys.len());
        for key in keys {
            if Some(key) == anchor_key {
                anchor = Some(order.len());
            }
            let old_item = self.items.get(key);
            let old_row = previous.get(key).copied();
            let item = changes
                .remove(key)
                .or(old_item.map(Arc::as_ref))
                .context("native list patch is missing a row")?;
            let shared = old_item.filter(|old| old.as_ref() == item);
            let row = match old_row {
                Some(old) => RowVersion {
                    key: old.key.clone(),
                    revision: if shared.is_some() {
                        old.revision
                    } else {
                        revision
                    },
                },
                None => RowVersion {
                    key: Arc::from(key),
                    revision,
                },
            };
            let item = shared.cloned().unwrap_or_else(|| Arc::new(item.clone()));
            ensure!(
                items.insert(row.key.clone(), item).is_none(),
                "native list keys must be unique"
            );
            order.push(row);
        }
        ensure!(changes.is_empty(), "invalid native list patch key");
        self.items = items;
        self.legacy_positions = (!self.indexed_events).then(|| {
            order
                .iter()
                .enumerate()
                .map(|(index, row)| (row.key.clone(), index))
                .collect()
        });
        self.order = NativeOrder::new(&order);
        self.revision = revision;
        Ok(anchor)
    }

    fn patch(
        &mut self,
        props: &Map<String, Json>,
        key_field: &str,
    ) -> Result<ListEdit> {
        let revision = self.revision + 1;
        let mut removed = Vec::new();
        let mut inserted = Vec::new();
        let splice = if let Some(value) = props.get("itemSplice") {
            let index = list_index(&value["index"])?;
            let remove = list_index(&value["remove"])?;
            let rows = value["items"]
                .as_array()
                .context("NativeList splice requires an items array")?;
            let len = self.order.len();
            ensure!(
                index <= len && remove <= len - index && rows.len() <= MAX_ROWS - (len - remove),
                "invalid native list splice range"
            );
            let mut seen = FxHashSet::default();
            let mut order = Vec::with_capacity(rows.len());
            for item in rows {
                let key = item_key(item, key_field)?;
                ensure!(
                    !self.items.contains_key(key) && seen.insert(key),
                    "invalid native list splice key"
                );
                order.push(RowVersion {
                    key: Arc::from(key),
                    revision,
                });
                inserted.push(Arc::new(item.clone()));
            }
            let range = index..index + remove;
            removed.extend(
                range
                    .clone()
                    .map(|row| self.order.get(row).unwrap().clone()),
            );
            Some(ListSplice {
                range,
                inserted: order,
            })
        } else {
            None
        };

        let changes = item_changes(props)?;
        ensure!(
            splice.is_none() || changes.is_empty(),
            "native list splice cannot include replacements"
        );
        let indices = props
            .get("itemIndices")
            .map(|value| {
                value
                    .as_array()
                    .context("invalid native list patch indices")
            })
            .transpose()?;
        ensure!(
            indices.is_none_or(|indices| indices.len() == changes.len()),
            "invalid native list patch indices"
        );
        if indices.is_none() && !changes.is_empty() {
            self.legacy_positions.get_or_insert_with(|| {
                self.order
                    .iter()
                    .enumerate()
                    .map(|(index, row)| (row.key.clone(), index))
                    .collect()
            });
        }
        let mut seen = FxHashSet::default();
        let mut replacements = Vec::new();
        for (offset, item) in changes.iter().enumerate() {
            let key = item_key(item, key_field)?;
            let index = match indices {
                Some(indices) => list_index(&indices[offset])?,
                None => *self
                    .legacy_positions
                    .as_ref()
                    .and_then(|positions| positions.get(key))
                    .context("invalid native list patch key")?,
            };
            let before = self
                .order
                .get(index)
                .filter(|row| &*row.key == key)
                .context("invalid native list patch key")?;
            ensure!(seen.insert(index), "duplicate native list patch key");
            if self.items[key].as_ref() != item {
                replacements.push((index, before.clone(), Arc::new(item.clone())));
            }
        }

        let previous = self.revision;
        if let Some(splice) = &splice {
            for row in &removed {
                self.items.remove(&row.key);
            }
            for (row, item) in splice.inserted.iter().zip(inserted) {
                self.items.insert(row.key.clone(), item);
            }
            self.order.splice(splice.range.clone(), &splice.inserted);
            self.legacy_positions = None;
        }
        let changed: Vec<_> = replacements
            .into_iter()
            .map(|(index, before, item)| {
                self.items.insert(before.key.clone(), item);
                self.order.set(
                    index,
                    RowVersion {
                        key: before.key.clone(),
                        revision,
                    },
                );
                (index, before)
            })
            .collect();
        if splice.is_some() || !changed.is_empty() {
            self.revision = revision;
        }
        Ok(ListEdit {
            previous,
            revision: self.revision,
            splice,
            removed,
            changed,
        })
    }
}

fn item_key<'a>(item: &'a Json, key_field: &str) -> Result<&'a str> {
    item.get(key_field)
        .and_then(Json::as_str)
        .context("native list keys must be strings")
}

fn item_changes(props: &Map<String, Json>) -> Result<&[Json]> {
    let changes = props
        .get("itemChanges")
        .map(|value| {
            value
                .as_array()
                .context("NativeList requires an itemChanges array")
        })
        .transpose()?;
    ensure!(
        changes.is_none_or(|items| items.len() <= MAX_ROWS),
        "native list patch is too large"
    );
    Ok(changes.map_or(&[], Vec::as_slice))
}

fn list_index(value: &Json) -> Result<usize> {
    value
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .context("invalid native list index")
}

fn resolve(value: &Json, item: &Json, index: usize) -> Result<Json> {
    if let Some(parts) = value.get("$text").and_then(Json::as_array) {
        let mut text = String::new();
        for part in parts {
            if let Some(literal) = part.as_str() {
                text.push_str(literal);
            } else if let Some(base @ 0..=1) = part.get("index").and_then(Json::as_u64) {
                text.push_str(&(index + base as usize).to_string());
            } else {
                let field = part["field"].as_str().context("invalid collection text")?;
                match &item[field] {
                    Json::String(s) => text.push_str(s),
                    Json::Number(n) => text.push_str(&n.to_string()),
                    Json::Null => text.push_str(part["fallback"].as_str().unwrap_or_default()),
                    Json::Bool(_) => {}
                    _ => bail!("expected primitive collection text"),
                }
            }
        }
        return Ok(Json::String(text));
    }
    if let Some(field) = value.get("$field").and_then(Json::as_str) {
        return Ok(item[field].clone());
    }
    let Some(binding) = value.as_object().filter(|value| value.contains_key("$value")) else { return Ok(value.clone()); };
    ensure!(binding.get("$value") == Some(&json!(0)), "list templates bind row fields; include derived values in the row data");
    let mut selected = item;
    for key in binding.get("path").and_then(Json::as_array).context("invalid row binding path")? {
        selected = match key {
            Json::String(key) => selected.get(key),
            Json::Number(index) => index.as_u64().and_then(|index| selected.get(index as usize)),
            _ => None,
        }.context("row binding path does not exist")?;
    }
    Ok(selected.clone())
}

impl ReactTree {
    #[cfg(feature = "perf")]
    pub(super) fn native_list_storage_diagnostics(&self) -> Json {
        let rows: usize = self
            .native_lists
            .values()
            .map(NativeList::len)
            .sum();
        json!({"automatic": self.native_lists.len(), "automatic_rows": rows,
            "flat": 0, "flat_records": 0, "flat_versions": 0})
    }

    pub fn route_native_message(&self, message: String) -> Result<String> {
        if !cfg!(feature = "ui-lists") || self.native_events.is_empty() {
            return Ok(message);
        }
        let mut event: Json = serde_json::from_str(&message)?;
        if event.get("type").and_then(Json::as_str) != Some("event") {
            return Ok(message);
        }
        let Some(id) = event.get("id").and_then(Json::as_u64).map(|id| id as usize) else {
            return Ok(message);
        };
        let Some(row) = self.native_events.get(&id) else {
            return Ok(message);
        };
        if let Some(list) = row.list {
            let name = event["name"].clone();
            event["id"] = json!(list);
            event["name"] = json!("onRowEvent");
            let args = event["args"]
                .as_array_mut()
                .context("invalid event arguments")?;
            let mut identity = None;
            if let Some(list) = self
                .native_lists
                .get(&list)
                .filter(|list| list.indexed_events)
            {
                let mounted = list.rows.get(&row.key).context("native event row is not mounted")?;
                if list.collection.is_some() {
                    identity = Some((*mounted.item).clone());
                }
                args.insert(0, json!(mounted.index));
            }
            args.splice(0..0, [identity.unwrap_or_else(|| json!(row.key)), json!(row.target), name]);
        } else {
            event["id"] = json!(row.target);
            event["args"]
                .as_array_mut()
                .context("invalid event arguments")?
                .insert(0, json!(row.key));
        }
        Ok(event.to_string())
    }

    fn row_operations(
        &mut self,
        template: &Template,
        item: &Json,
        index: usize,
        key: &str,
        parent: usize,
        previous: Option<&Row>,
        cursor: &mut usize,
        nodes: &mut Vec<usize>,
        operations: &mut Vec<Operation>,
        depth: usize,
        event_list: Option<usize>,
    ) -> Result<usize> {
        ensure!(
            depth < 128 && *cursor < 4096,
            "native row template is too large"
        );
        ensure!(
            !matches!(
                template.kind,
                HostKind::Root | HostKind::NativeList | HostKind::List | HostKind::PlayingScreen
            ),
            "unsupported row template node"
        );
        let id = match previous.and_then(|row| row.nodes.get(*cursor)) {
            Some(id) => *id,
            None => self.native_id()?,
        };
        *cursor += 1;
        nodes.push(id);
        if previous.is_some() && template.update == RowUpdate::Text {
            let text = resolve(&template.props["text"], item, index)?;
            let value = text.as_str().unwrap_or_default();
            if let Some(Operation::Text { ids, values }) = operations.last_mut() {
                ids.push(id);
                values.push(value.into());
            } else {
                operations.push(Operation::Text { ids: vec![id], values: vec![value.into()] });
            }
        } else if previous.is_none() || template.update == RowUpdate::Props {
            let mut props = template
                .props
                .iter()
                .map(|(name, value)| Ok((name.clone(), resolve(value, item, index)?)))
                .collect::<Result<Map<_, _>>>()?;
            if event_list.is_some() {
                props.retain(|_, value| !value.is_null());
            }
            let hidden = props
                .remove("hidden")
                .map(|value| value.as_bool().context("hidden must be a boolean"))
                .transpose()?
                .unwrap_or(false);
            if let Some(previous) = previous {
                let before = template
                    .props
                    .get("hidden")
                    .map(|value| resolve(value, &previous.item, previous.index))
                    .transpose()?
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                operations.push(Operation::Update { id, props });
                if hidden != before {
                    operations.push(Operation::Hidden { id, value: hidden });
                }
            } else {
                self.native_events.insert(
                    id,
                    RowEvent {
                        target: template.id,
                        key: key.to_owned(),
                        list: event_list,
                    },
                );
                operations.push(Operation::Create {
                    id,
                    r#type: template.kind,
                    props,
                });
                // The window owns root placement, including inserts before retained rows.
                if depth != 0 {
                    operations.push(Operation::Insert { id, parent, before: None });
                }
                if hidden {
                    operations.push(Operation::Hidden { id, value: true });
                }
            }
        }
        for child in &template.children {
            self.row_operations(
                child,
                item,
                index,
                key,
                id,
                previous,
                cursor,
                nodes,
                operations,
                depth + 1,
                event_list,
            )?;
        }
        Ok(id)
    }

    // Scrolling leaves the data and order intact. Only the two exposed edges
    // need host edits, even when the window moves by several rows.
    fn slide_window(
        &mut self,
        id: usize,
        list: &mut NativeList,
        start: usize,
        end: usize,
        operations: &mut Vec<Operation>,
    ) -> Result<()> {
        let overlap = start.max(list.start)..end.min(list.start + list.rows.len());
        list.rows.retain(|_, row| {
            if overlap.contains(&row.index) { return true; }
            operations.push(Operation::Remove { id: row.root, parent: id });
            false
        });
        let first = if overlap.is_empty() {
            None
        } else {
            let key = list.key(overlap.start).context("Missing retained row")?;
            Some(list.rows.get(key).context("Missing retained row")?.root)
        };
        for index in (start..end).filter(|index| !overlap.contains(index)) {
            let (key, item) = match &list.collection {
                Some(view) => (
                    Arc::from(view.key(index).context("Invalid collection key")?),
                    view.row(index).context("Invalid collection record")?,
                ),
                None => {
                    let key = list.order.get(index).context("Missing native row")?.key.clone();
                    let item = list.items[&key].clone();
                    (key, item)
                }
            };
            let root = self.update_row(id, list, &key, index, item, operations)?;
            let before = if index < overlap.start { first } else { None };
            operations.push(Operation::Insert { id: root, parent: id, before });
        }
        list.start = start;
        Ok(())
    }

    fn mount_window(
        &mut self,
        id: usize,
        list: &mut NativeList,
        start: usize,
        end: usize,
        operations: &mut Vec<Operation>,
    ) -> Result<()> {
        let start = start.min(list.len());
        let end = end.min(list.len()).max(start);
        let wanted: Vec<Arc<str>> = (start..end)
            .map(|index| match &list.collection {
                Some(view) => view.key(index).map(Arc::from).context("Invalid collection key"),
                None => Ok(list.order.get(index).unwrap().key.clone()),
            })
            .collect::<Result<_>>()?;
        let already_ordered = wanted.len() == list.rows.len()
            && wanted
                .first()
                .and_then(|key| list.rows.get(&**key))
                .is_some_and(|first| {
                    wanted.iter().enumerate().all(|(offset, key)| {
                        list.rows
                            .get(&**key)
                            .is_some_and(|row| row.index == first.index + offset)
                    })
                });
        let wanted_keys: FxHashSet<_> = wanted.iter().map(|key| &**key).collect();
        list.rows.retain(|key, row| {
            if wanted_keys.contains(key.as_str()) {
                return true;
            }
            operations.push(Operation::Remove {
                id: row.root,
                parent: id,
            });
            false
        });
        for (index, key) in (start..end).zip(wanted) {
            let previous = list.rows.get_mut(&*key);
            let item = match &list.collection {
                Some(_) if previous.as_ref().is_some_and(|row| row.index == index && row.revision == list.revision) => None,
                Some(view) => Some(view.row(index).context("Invalid collection record")?),
                None => Some(list.items[&key].clone()),
            };
            if let Some(item) = item {
                if let Some(previous) = previous.filter(|row| {
                    (list.collection.is_none() || row.index == index)
                        && (Arc::ptr_eq(&row.item, &item) || row.item == item)
                }) {
                    previous.index = index;
                    previous.revision = list.revision;
                } else {
                    self.update_row(id, list, &key, index, item, operations)?;
                }
            }
            if !already_ordered {
                operations.push(Operation::Insert {
                    id: list.rows[&*key].root,
                    parent: id,
                    before: None,
                });
            }
        }
        list.start = start;
        Ok(())
    }

    fn update_row(
        &mut self,
        id: usize,
        list: &mut NativeList,
        key: &str,
        index: usize,
        item: Arc<Json>,
        operations: &mut Vec<Operation>,
    ) -> Result<usize> {
        let mut nodes = Vec::new();
        let root = self.row_operations(
            &list.template,
            &item,
            index,
            key,
            id,
            list.rows.get(key),
            &mut 0,
            &mut nodes,
            operations,
            0,
            list.event_list,
        )?;
        list.rows.insert(
            key.to_owned(),
            Row {
                root,
                index,
                nodes,
                item,
                revision: list.revision,
            },
        );
        Ok(root)
    }

    pub(super) fn expand_native_lists(
        &mut self,
        operations: Vec<Operation>,
        engine: &mut Engine,
    ) -> Result<Vec<Operation>> {
        if !cfg!(feature = "ui-lists") {
            return Ok(operations);
        }
        // Materialise each window at its last update, before any later removal.
        let mut batches: FxHashMap<usize, NativeListBatch> = FxHashMap::default();
        for (index, operation) in operations.iter().enumerate() {
            let id = match operation {
                Operation::Create { id, r#type: HostKind::NativeList, .. } => id,
                Operation::Update { id, .. }
                    if self.native_lists.contains_key(id) || batches.contains_key(id) => id,
                _ => continue,
            };
            batches.entry(*id).or_default().last_update = index;
        }
        if batches.is_empty() { return Ok(operations); }
        let mut expanded = Vec::with_capacity(operations.len());
        let mut snapshot = None;
        for (index, mut operation) in operations.into_iter().enumerate() {
            if let Operation::CollectionRows { id, rows } = operation {
                snapshot = Some((id, rows));
                continue;
            }
            let (id, props) = match &mut operation {
                Operation::Create {
                    id,
                    r#type: HostKind::NativeList,
                    props,
                } => (*id, props),
                Operation::Update { id, props } if self.native_lists.contains_key(id) => {
                    (*id, props)
                }
                _ => {
                    expanded.push(operation);
                    continue;
                }
            };
            let collection = if let Some((target, rows)) = snapshot.take() {
                ensure!(id == target, "invalid collection snapshot target");
                Some(rows)
            } else {
                None
            };
            let key_field = props
                .get("keyField")
                .or_else(|| props.get("key"))
                .and_then(Json::as_str)
                .context("NativeList requires a key field")?;
            let template: Option<Template> = props
                .get("template")
                .map(|value| -> Result<Template> {
                    let mut template: Template = serde_json::from_str(
                        value.as_str().context("invalid native list template")?,
                    )?;
                    template.plan();
                    Ok(template)
                })
                .transpose()?;
            let gap = props.get("gap").and_then(Json::as_f64).unwrap_or(47.0) as f32;
            ensure!(
                gap.is_finite() && gap >= 0.0,
                "native list gap must be finite and non-negative"
            );
            let full = collection.is_some() || props.contains_key("items") || props.contains_key("itemKeys");
            ensure!(
                !full || !props.contains_key("itemSplice"),
                "native list splice requires a delta update"
            );
            let batch = batches.get_mut(&id).unwrap();
            let mut list = if let Some(list) = self.native_lists.remove(&id) {
                list
            } else {
                ensure!(
                    collection.is_some() || props.contains_key("items"),
                    "NativeList requires an items array on mount"
                );
                NativeList {
                    template: template.clone().context("NativeList requires a template")?,
                    event_list: (props.get("onRowEvent") == Some(&Json::Bool(true))).then_some(id),
                    indexed_events: props.get("indexedRowEvents") == Some(&Json::Bool(true)),
                    items: FxHashMap::default(),
                    order: NativeOrder::default(),
                    collection: None,
                    legacy_positions: None,
                    revision: 0,
                    start: 0,
                    rows: FxHashMap::default(),
                    gap,
                    follow_end: false,
                }
            };
            let updated = (|| -> Result<Option<ListEdit>> {
                ensure!(
                    template
                        .as_ref()
                        .is_none_or(|template| list.template == *template),
                    "native list templates cannot change after mount"
                );
                ensure!(list.revision == 0 || list.collection.is_some() == collection.is_some(),
                    "cannot change native list source");
                if (full || props.contains_key("itemSplice")) && batch.window.is_none() {
                    let visible = engine.list_metrics.get(&id)
                        .zip(engine.react_list_positions.get(&id))
                        .zip(engine.scene.scroll_clip)
                        .map_or(list.start, |((metrics, top), clip)| {
                            metrics.index_at(engine.scroll_offset + clip.y - top)
                        });
                    let key = list.key(visible).map(Arc::from);
                    batch.window = Some(WindowAnchor {
                        start: list.start,
                        leading_rows: visible.saturating_sub(list.start),
                        index: key.as_ref().map(|_| visible),
                        key,
                    });
                }
                if let Some(rows) = collection {
                    let window = batch.window.as_mut().unwrap();
                    window.index = window.key.as_deref().and_then(|key| rows.position(key));
                    if list.collection.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &rows)) {
                        list.revision += 1;
                        list.collection = Some(rows);
                    }
                    Ok(None)
                } else if full {
                    let window = batch.window.as_mut().unwrap();
                    window.index = list.rebuild(props, key_field, window.key.as_deref())?;
                    Ok(None)
                } else {
                    let edit = list.patch(props, key_field)?;
                    if let Some(splice) = &edit.splice
                        && let Some(window) = &mut batch.window
                        && let Some(key) = &window.key
                    {
                        window.index = splice.map_anchor(window.index, key);
                    }
                    Ok(Some(edit))
                }
            })();
            let edit = match updated {
                Ok(edit) => edit,
                Err(error) => {
                    if list.revision != 0 {
                        self.native_lists.insert(id, list);
                    }
                    return Err(error);
                }
            };
            list.gap = gap;
            list.follow_end = props.get("followEnd") == Some(&Json::Bool(true));
            let initial_end = props.get("initialEnd") == Some(&Json::Bool(true));
            for field in [
                "items",
                "itemChanges",
                "itemIndices",
                "itemSplice",
                "itemKeys",
                "template",
                "indexedRowEvents",
            ] {
                props.remove(field);
            }
            expanded.push(operation);
            if let Some(window) = &batch.window
                && index == batch.last_update
            {
                let start = if list.rows.is_empty() && initial_end {
                    list.len().saturating_sub(32)
                } else {
                    window.index.map_or(
                        window.start.min(list.len().saturating_sub(1)),
                        |index| index.saturating_sub(window.leading_rows),
                    )
                };
                let end = start + list.rows.len().max(32);
                self.mount_window(id, &mut list, start, end, &mut expanded)?;
            }
            if let Some(edit) = edit.filter(|edit| edit.previous != edit.revision) {
                if batch.window.is_none() {
                    for (index, before) in &edit.changed {
                        if list.rows.contains_key(&*before.key) {
                            let item = list.items[&before.key].clone();
                            self.update_row(id, &mut list, &before.key, *index, item, &mut expanded)?;
                        }
                    }
                }
                if let Some(metrics) = engine.list_metrics.get_mut(&id) {
                    metrics.queue_edit(edit);
                }
            }
            self.native_lists.insert(id, list);
        }
        Ok(expanded)
    }

    pub(super) fn render_native_list(
        &self,
        id: usize,
        host: &HostNode,
        depth: usize,
    ) -> Result<Option<Node>> {
        let list = self
            .native_lists
            .get(&id)
            .context("native list is not mounted")?;
        Ok(Some(Node {
            identity: NodeIdentity(id),
            kind: NodeKind::ReactList {
                children: self.children(host, depth)?,
                start: list.start,
                rows: if let Some(view) = &list.collection {
                    ListRows::Window {
                        total: view.len(),
                        start: list.start,
                        keys: (list.start..list.start + list.rows.len())
                            .map(|i| view.key(i).map(str::to_owned).context("Invalid collection key"))
                            .collect::<Result<_>>()?,
                    }
                } else {
                    ListRows::Native(list.order.clone())
                },
                revision: list.revision,
                gap: list.gap,
                follow_end: list.follow_end,
            },
        }))
    }

    pub fn refresh_native_lists(&mut self, engine: &mut Engine) -> Result<()> {
        if !cfg!(feature = "ui-lists") { return Ok(()); }
        // Each pass measures the newly materialised rows and refines the estimated window.
        for _ in 0..8 {
            let Some(clip) = engine.scene.scroll_clip else { break; };
            let windows: Vec<_> = engine.react_list_positions.iter().filter_map(|(id, top)| {
                let list = self.native_lists.get(id)?;
                let metrics = engine.list_metrics.get(id)?;
                let offset = clip.y + engine.scroll_offset - top;
                // Fetch collection pages in larger chunks. Smaller in-memory steps spread
                // row creation across frames during a fast fling.
                let buffer = if list.collection.is_some() { 1.0 } else { 1.75 };
                if metrics.covers_viewport(offset, clip.height, buffer) { return None; }
                let (start, end) = metrics.window(offset, clip.height);
                (list.start != start || list.rows.len() != end - start).then_some((*id, start, end))
            }).collect();
            if windows.is_empty() { break; }
            let mut operations = Vec::new();
            for (id, start, end) in windows {
                let mut list = self.native_lists.remove(&id).unwrap();
                self.slide_window(id, &mut list, start, end, &mut operations)?;
                self.native_lists.insert(id, list);
            }
            self.apply(ReactCommit(operations), engine)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../test/unit/core-native-list.rs"]
mod tests;
