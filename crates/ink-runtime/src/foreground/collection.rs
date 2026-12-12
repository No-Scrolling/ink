//! The serial worker returns pages to JavaScript or shares an immutable
//! query result with the renderer for compiled collection rows.
use crate::{NativeCall, Responder};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MAX_ROWS: usize = 100_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Store {
    tables: HashMap<u64, Table>,
}

#[derive(Deserialize)]
struct Definition {
    key: String,
    fields: Vec<String>,
}

struct Table {
    definition: Definition,
    rows: Vec<Row>,
    positions: Arc<HashMap<String, usize>>,
    bytes: usize,
    selection: Option<(Query, Vec<usize>)>,
}

struct Row {
    value: Arc<Value>,
    search: String,
    bytes: usize,
}

#[derive(PartialEq, Deserialize)]
struct Query {
    search: String,
    sort: Option<String>,
    descending: bool,
}

#[derive(Deserialize)]
struct Window {
    anchor: Option<String>,
    before: usize,
    from_end: bool,
}

#[derive(Serialize)]
struct Page<'a> {
    items: Vec<&'a Value>,
    total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<usize>,
}

impl Store {
    pub fn run(&mut self, call: NativeCall, responder: &Responder) -> Result<String> {
        let mut payload = call.payload;
        let id = payload["id"]
            .as_u64()
            .context("Invalid collection handle")?;
        if call.operation == "open" {
            let definition: Definition = serde_json::from_value(payload)?;
            ensure!(
                definition.fields.len() <= 32
                    && definition.fields.iter().all(|s| s.len() <= 256)
                    && definition.key.len() <= 256,
                "Invalid collection fields"
            );
            ensure!(
                self.tables.len() < 32 && !self.tables.contains_key(&id),
                "Collection unavailable"
            );
            self.tables.insert(
                id,
                Table {
                    definition,
                    rows: Vec::new(),
                    positions: Arc::default(),
                    bytes: 0,
                    selection: None,
                },
            );
            return Ok("null".into());
        }
        if call.operation == "close" {
            self.tables.remove(&id);
            return Ok("null".into());
        }
        let used: usize = self.tables.values().map(|t| t.bytes).sum();
        let table = self.tables.get_mut(&id).context("Collection is closed")?;
        match call.operation.as_str() {
            "write" => {
                let Value::Array(rows) = payload["rows"].take() else {
                    bail!("Expected rows")
                };
                table.write(rows, payload["insert"] == true, MAX_BYTES - used)?;
            }
            "remove" => {
                let keys: HashSet<String> = serde_json::from_value(payload["keys"].take())?;
                let mut positions = HashMap::with_capacity(table.rows.len());
                table.rows.retain(|row| {
                    let key = row.value[&table.definition.key].as_str().unwrap();
                    if keys.contains(key) {
                        table.bytes -= row.bytes;
                        return false;
                    }
                    positions.insert(key.to_owned(), positions.len());
                    true
                });
                table.positions = Arc::new(positions);
                table.selection = None;
            }
            "snapshot" => {
                let token = payload["token"]
                    .as_u64()
                    .context("Invalid snapshot token")?;
                let text_fields: Vec<String> =
                    serde_json::from_value(payload["textFields"].take())?;
                let query = serde_json::from_value(payload)?;
                let Some(snapshot) =
                    table.snapshot(query, &text_fields, || responder.is_pending(call.id))?
                else {
                    return Ok("react".into());
                };
                let total = snapshot.rows.len();
                let mut snapshots = responder.snapshots.lock().unwrap();
                ensure!(responder.is_pending(call.id), "Cancelled");
                ensure!(
                    !snapshots.contains_key(&token),
                    "Duplicate collection snapshot"
                );
                if snapshots.len() >= 64 {
                    return Ok("react".into());
                }
                snapshots.insert(token, Arc::new(snapshot));
                return Ok(total.to_string());
            }
            "query" => {
                let limit = payload["limit"].as_u64().context("Invalid page length")?;
                let offset = payload["offset"].as_u64().context("Invalid page offset")?;
                ensure!(
                    (1..=512).contains(&limit) && offset <= MAX_ROWS as u64,
                    "Invalid collection page"
                );
                let window = serde_json::from_value(payload["window"].take())?;
                let query = serde_json::from_value(payload)?;
                return table.page(query, offset as usize, limit as usize, window, || {
                    responder.is_pending(call.id)
                });
            }
            _ => bail!("Unknown collection operation"),
        }
        Ok("null".into())
    }
}

impl Table {
    fn write(&mut self, rows: Vec<Value>, insert: bool, spare: usize) -> Result<()> {
        // Validate and budget the complete patch before mutating any retained row.
        let mut keys = HashSet::new();
        let mut next_size = self.bytes;
        let mut count = self.rows.len();
        let mut changes = Vec::with_capacity(rows.len());
        for value in rows {
            let key = value[&self.definition.key]
                .as_str()
                .context("Collection keys must be strings")?
                .to_owned();
            ensure!(keys.insert(key.clone()), "Duplicate collection key");
            if let Some(&index) = self.positions.get(&key) {
                ensure!(!insert, "Duplicate collection key");
                next_size -= self.rows[index].bytes;
            } else {
                count += 1;
            }
            let search = self
                .definition
                .fields
                .iter()
                .filter_map(|field| value[field].as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            let bytes = value.to_string().len() + search.len() + key.len() + 64;
            next_size += bytes;
            ensure!(
                count <= MAX_ROWS && next_size <= self.bytes + spare,
                "Collection capacity exceeded"
            );
            changes.push((
                key,
                Row {
                    value: Arc::new(value),
                    search,
                    bytes,
                },
            ));
        }
        for (key, row) in changes {
            if let Some(&index) = self.positions.get(&key) {
                self.rows[index] = row;
            } else {
                Arc::make_mut(&mut self.positions).insert(key, self.rows.len());
                self.rows.push(row);
            }
        }
        self.bytes = next_size;
        self.selection = None;
        Ok(())
    }

    fn select(&mut self, mut query: Query, active: impl Fn() -> bool) -> Result<bool> {
        query.search = query.search.to_lowercase();
        let natural = query.search.is_empty() && query.sort.is_none();
        if !natural && self.selection.as_ref().is_none_or(|(old, _)| old != &query) {
            let mut order = Vec::new();
            for (index, row) in self.rows.iter().enumerate() {
                if index % 256 == 0 {
                    ensure!(active(), "Cancelled");
                }
                if query.search.is_empty() || row.search.contains(&query.search) {
                    order.push(index);
                }
            }
            if let Some(field) = &query.sort {
                let mut numbers = None;
                for &index in &order {
                    let v = &self.rows[index].value[field];
                    ensure!(
                        v.is_string() || v.is_number(),
                        "Sort fields must be strings or numbers"
                    );
                    ensure!(
                        *numbers.get_or_insert(v.is_number()) == v.is_number(),
                        "Inconsistent sort field types"
                    );
                }
                order.sort_by(|&a, &b| {
                    let a = &self.rows[a].value[field];
                    let b = &self.rows[b].value[field];
                    let result = if let Some(a) = a.as_f64() {
                        a.partial_cmp(&b.as_f64().unwrap()).unwrap()
                    } else {
                        a.as_str().cmp(&b.as_str())
                    };
                    if query.descending {
                        result.reverse()
                    } else {
                        result
                    }
                });
            }
            ensure!(active(), "Cancelled");
            self.selection = Some((query, order));
        }
        Ok(natural)
    }

    fn snapshot(
        &mut self,
        query: Query,
        text_fields: &[String],
        active: impl Fn() -> bool,
    ) -> Result<Option<ink_protocol::CollectionRows>> {
        let natural = self.select(query, &active)?;
        let order = if natural {
            None
        } else {
            self.selection.as_ref().map(|(_, rows)| rows)
        };
        let total = order.map_or(self.rows.len(), Vec::len);
        let mut rows = Vec::with_capacity(total);
        let mut ranks = order.map(|_| vec![u32::MAX; self.rows.len()]);
        for index in 0..total {
            if index % 256 == 0 {
                ensure!(active(), "Cancelled");
            }
            let source = order.map_or(index, |indices| indices[index]);
            let row = &self.rows[source];
            // Rich text and JS-specific number formatting need the React renderer.
            if text_fields.iter().any(|field| match &row.value[field] {
                Value::Number(n) => n
                    .as_i64()
                    .is_none_or(|v| v.unsigned_abs() > 9_007_199_254_740_991),
                Value::Object(_) | Value::Array(_) => true,
                _ => false,
            }) {
                return Ok(None);
            }
            if let Some(ranks) = &mut ranks {
                ranks[source] = index as u32;
            }
            rows.push(row.value.clone());
        }
        Ok(Some(ink_protocol::CollectionRows {
            key: self.definition.key.clone(),
            rows,
            positions: self.positions.clone(),
            ranks,
        }))
    }

    fn page(
        &mut self,
        query: Query,
        offset: usize,
        limit: usize,
        window: Option<Window>,
        active: impl Fn() -> bool,
    ) -> Result<String> {
        let order = if self.select(query, active)? {
            None
        } else {
            self.selection.as_ref().map(|(_, rows)| rows)
        };
        let total = order.map_or(self.rows.len(), Vec::len);
        let start = window.as_ref().map(|window| {
            let last = total.saturating_sub(limit);
            if window.from_end {
                return last;
            }
            let anchor = window
                .anchor
                .as_ref()
                .and_then(|key| self.positions.get(key));
            let position = anchor.and_then(|&row| match order {
                Some(indices) => indices.iter().position(|&i| i == row),
                None => Some(row),
            });
            position
                .map_or(offset, |index| index.saturating_sub(window.before))
                .min(last)
        });
        let first = start.unwrap_or(offset);
        // A sort can bring large rows from separate writes together. Reserve
        // space for the result envelope and escaping the JSON inside a string.
        let mut bytes = 0;
        let items = (first..(first + limit).min(total))
            .map(|index| &self.rows[order.map_or(index, |indices| indices[index])])
            .take_while(|row| {
                let first = bytes == 0;
                bytes += row.bytes;
                window.is_none() || first || bytes <= (crate::MAX_MESSAGE_BYTES - 1024) / 2
            })
            .map(|row| row.value.as_ref())
            .collect();
        Ok(serde_json::to_string(&Page {
            items,
            total,
            offset: start,
        })?)
    }
}
