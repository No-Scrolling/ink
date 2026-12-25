use super::*;
use crate::list::{ListEdit, ListRows, ListSplice, NativeOrder, RowVersion};

const MAX_ROWS: usize = 100_000;

#[derive(Clone, PartialEq)]
struct Template {
    id: usize,
    kind: HostKind,
    props: Props,
    children: Vec<Template>,
}

impl Template {
    fn read(value: &Json) -> Result<Self> {
        let fields = value.as_object().filter(|fields| fields.len() == 4).context("invalid native list template")?;
        Ok(Self {
            id: required(fields, "id", Json::as_u64)? as usize,
            kind: required(fields, "type", |value| value.as_str().and_then(HostKind::from_name))?,
            props: required(fields, "props", Json::as_object)?.clone().into(),
            children: required(fields, "children", Json::as_array)?.iter().map(Self::read).collect::<Result<_>>()?,
        })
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
}

#[derive(Clone)]
pub(super) struct NativeList {
    template: Template,
    event_list: Option<usize>,
    indexed_events: bool,
    items: FxHashMap<Arc<str>, Arc<Json>>,
    order: NativeOrder,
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

    fn rebuild(
        &mut self,
        props: &Props,
        key_field: &str,
        anchor_key: Option<&str>,
    ) -> Result<Option<usize>> {
        let mut changes = FxHashMap::default();
        let keys = if let Some(data) = props.get(prop!("items")) {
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
            let keys = props[prop!("itemKeys")]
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
        props: &Props,
        key_field: &str,
    ) -> Result<ListEdit> {
        let revision = self.revision + 1;
        let mut removed = Vec::new();
        let mut inserted = Vec::new();
        let splice = if let Some(value) = props.get(prop!("itemSplice")) {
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
            .get(prop!("itemIndices"))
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

fn item_changes(props: &Props) -> Result<&[Json]> {
    let changes = props
        .get(prop!("itemChanges"))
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

fn resolve(value: &Json, item: &Json) -> Result<Json> {
    let Some(binding) = value.as_object().filter(|value| value.contains_key("$value")) else { return Ok(value.clone()); };
    ensure!(binding.get("$value") == Some(&0.into()), "list templates bind row fields; include derived values in the row data");
    let mut selected = item;
    for key in binding.get("path").and_then(Json::as_array).context("invalid row binding path")? {
        selected = match key {
            Json::String(key) => selected.get(key),
            Json::Number(_) => key.as_u64().and_then(|index| selected.as_array()?.get(index as usize)),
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
            .map(|list| list.order.len())
            .sum();
        Json::object([("automatic", self.native_lists.len().into()), ("automatic_rows", rows.into()),
            ("flat", 0.into()), ("flat_records", 0.into()), ("flat_versions", 0.into())])
    }

    pub fn route_native_message(&self, mut event: Json) -> Result<Json> {
        if !cfg!(feature = "ui-lists") || self.native_events.is_empty() {
            return Ok(event);
        }
        if event.get("type").and_then(Json::as_str) != Some("event") {
            return Ok(event);
        }
        let Some(id) = event.get("id").and_then(Json::as_u64).map(|id| id as usize) else {
            return Ok(event);
        };
        let Some(row) = self.native_events.get(&id) else {
            return Ok(event);
        };
        let fields = event.as_object_mut().context("invalid event")?;
        let name = fields.insert("name", "onRowEvent".into()).context("invalid event name")?;
        fields.insert("id", row.list.unwrap_or(row.target).into());
        if row.list.is_none() {
            fields.insert("name", name.clone());
        }
        let args = match fields.get_mut("args") {
            Some(Json::Array(args)) => args,
            _ => bail!("invalid event arguments"),
        };
        if let Some(list) = row.list {
            if let Some(list) = self
                .native_lists
                .get(&list)
                .filter(|list| list.indexed_events)
            {
                let index = list
                    .rows
                    .get(&row.key)
                    .context("native event row is not mounted")?
                    .index;
                args.insert(0, index.into());
            }
            args.splice(0..0, [row.key.as_str().into(), row.target.into(), name]);
        } else {
            args.insert(0, row.key.as_str().into());
        }
        Ok(event)
    }

    fn row_operations(
        &mut self,
        template: &Template,
        item: &Json,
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
        let mut props = template
            .props
            .iter()
            .map(|(name, value)| Ok((name, resolve(value, item)?)))
            .collect::<Result<Props>>()?;
        if event_list.is_some() {
            props.retain(|value| !value.is_null());
        }
        let hidden = props
            .remove(prop!("hidden"))
            .map(|value| value.as_bool().context("hidden must be a boolean"))
            .transpose()?
            .unwrap_or(false);
        if let Some(previous) = previous {
            let before = template
                .props
                .get(prop!("hidden"))
                .map(|value| resolve(value, &previous.item))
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
            operations.push(Operation::Insert {
                id,
                parent,
                before: None,
            });
            if hidden {
                operations.push(Operation::Hidden { id, value: true });
            }
        }
        for child in &template.children {
            self.row_operations(
                child,
                item,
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

    fn mount_window(
        &mut self,
        id: usize,
        list: &mut NativeList,
        start: usize,
        end: usize,
        operations: &mut Vec<Operation>,
    ) -> Result<()> {
        let start = start.min(list.order.len());
        let end = end.min(list.order.len()).max(start);
        let wanted: Vec<_> = (start..end)
            .map(|index| list.order.get(index).unwrap().key.clone())
            .collect();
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
            let item = list.items[&key].clone();
            let previous = list.rows.get_mut(&*key);
            if let Some(previous) =
                previous.filter(|row| Arc::ptr_eq(&row.item, &item) || row.item == item)
            {
                previous.index = index;
            } else {
                self.update_row(id, list, &key, index, item, operations)?;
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
    ) -> Result<()> {
        let mut nodes = Vec::new();
        let root = self.row_operations(
            &list.template,
            &item,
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
            },
        );
        Ok(())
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
        let mut expanded = Vec::with_capacity(operations.len());
        for (index, mut operation) in operations.into_iter().enumerate() {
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
            let key_field = props
                .get(prop!("keyField"))
                .or_else(|| props.get(prop!("key")))
                .and_then(Json::as_str)
                .context("NativeList requires a key field")?;
            let template: Option<Template> = props
                .get(prop!("template"))
                .map(Template::read)
                .transpose()?;
            let gap = props.get(prop!("gap")).and_then(Json::as_f64).unwrap_or(47.0) as f32;
            ensure!(
                gap.is_finite() && gap >= 0.0,
                "native list gap must be finite and non-negative"
            );
            let full = props.contains_key(prop!("items")) || props.contains_key(prop!("itemKeys"));
            ensure!(
                !full || !props.contains_key(prop!("itemSplice")),
                "native list splice requires a delta update"
            );
            let batch = batches.get_mut(&id).unwrap();
            let mut list = if let Some(list) = self.native_lists.remove(&id) {
                list
            } else {
                ensure!(
                    props.contains_key(prop!("items")),
                    "NativeList requires an items array on mount"
                );
                NativeList {
                    template: template.clone().context("NativeList requires a template")?,
                    event_list: props.flag(prop!("onRowEvent"), false).then_some(id),
                    indexed_events: props.flag(prop!("indexedRowEvents"), false),
                    items: FxHashMap::default(),
                    order: NativeOrder::default(),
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
                if (full || props.contains_key(prop!("itemSplice"))) && batch.window.is_none() {
                    let visible = engine.list_metrics.get(&id)
                        .zip(engine.react_list_positions.get(&id))
                        .zip(engine.scene.scroll_clip)
                        .map_or(list.start, |((metrics, top), clip)| {
                            metrics.index_at(engine.scroll_offset + clip.y - top)
                        });
                    let key = list.order.get(visible).map(|row| row.key.clone());
                    batch.window = Some(WindowAnchor {
                        start: list.start,
                        leading_rows: visible.saturating_sub(list.start),
                        index: key.as_ref().map(|_| visible),
                        key,
                    });
                }
                if full {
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
            list.follow_end = props.flag(prop!("followEnd"), false);
            let initial_end = props.flag(prop!("initialEnd"), false);
            for field in [
                prop!("items"),
                prop!("itemChanges"),
                prop!("itemIndices"),
                prop!("itemSplice"),
                prop!("itemKeys"),
                prop!("template"),
                prop!("indexedRowEvents"),
            ] {
                props.remove(field);
            }
            expanded.push(operation);
            if let Some(window) = &batch.window
                && index == batch.last_update
            {
                let start = if list.rows.is_empty() && initial_end {
                    list.order.len().saturating_sub(32)
                } else {
                    window.index.map_or(
                        window.start.min(list.order.len().saturating_sub(1)),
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
                rows: ListRows::Native(list.order.clone()),
                revision: list.revision,
                gap: list.gap,
                follow_end: list.follow_end,
            }.into(),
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
                let (start, end) = metrics.window(clip.y + engine.scroll_offset - top, clip.height);
                (list.start != start || list.rows.len() != end - start).then_some((*id, start, end))
            }).collect();
            if windows.is_empty() { break; }
            let mut operations = Vec::new();
            for (id, start, end) in windows {
                let mut list = self.native_lists.remove(&id).unwrap();
                self.mount_window(id, &mut list, start, end, &mut operations)?;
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
