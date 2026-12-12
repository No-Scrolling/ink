//! The serial worker returns pages to JavaScript or shares an immutable
//! query result with the renderer for compiled collection rows.
mod packed;
mod records;
use crate::{AssetLoader, CollectionAsset, NativeCall, Responder};
use anyhow::{Context, Result, bail, ensure};
use ink_protocol::CollectionRows;
use packed::{MAX_PACKED, Packed};
use records::Records;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;

const MAX_ROWS: usize = 100_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;
// Reserve room for a result envelope and escaping the JSON inside a string.
const PAGE_BYTES: usize = (crate::MAX_MESSAGE_BYTES - 1024) / 2;

pub(super) struct Store {
    directory: Option<std::path::PathBuf>,
    tables: HashMap<u64, Table>,
}

#[derive(Deserialize)]
struct Definition {
    key: String,
    fields: Vec<String>,
}

struct Table {
    definition: Definition,
    records: Records,
    bytes: usize,
    selection: Option<(Query, Arc<Order>)>,
    checked_fields: Option<Vec<String>>,
}

#[derive(Clone)]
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
struct Page {
    items: Vec<Arc<Value>>,
    total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<usize>,
}

impl Store {
    pub fn new(directory: Option<std::path::PathBuf>) -> Self {
        Self {
            directory,
            tables: HashMap::new(),
        }
    }

    pub fn run(
        &mut self,
        call: NativeCall,
        responder: &Responder,
        assets: Option<&AssetLoader>,
    ) -> Result<String> {
        let mut payload = call.payload;
        if call.operation == "deleteSaved" {
            let path = packed::path(self.directory.as_deref(), &payload["name"])?;
            match std::fs::remove_file(path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            return Ok("null".into());
        }
        let id = payload["id"]
            .as_u64()
            .context("Invalid collection handle")?;
        if call.operation == "open" {
            let asset: Option<String> = serde_json::from_value(payload["asset"].take())?;
            let database_rows = payload.get_mut("databaseRows").map(Value::take);
            let saved = payload
                .get("saved")
                .map(|name| packed::path(self.directory.as_deref(), name))
                .transpose()?;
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
            let mut table = Table {
                definition,
                records: Records::default(),
                checked_fields: None,
                bytes: 0,
                selection: None,
            };
            if let Some(path) = saved {
                table.records.packed = Packed::restore(&path, &table.definition)?.map(Arc::new);
            } else if let Some(Value::String(rows)) = database_rows {
                table.write(serde_json::from_str(&rows)?, true, self.spare_bytes())?;
                ensure!(responder.is_pending(call.id), "Cancelled");
            } else if let Some(asset) = asset {
                let path = asset
                    .strip_prefix("asset://")
                    .context("Expected an imported collection asset")?;
                let hash = path
                    .strip_prefix("ink-assets/")
                    .and_then(|s| {
                        s.strip_suffix(".jsonl")
                            .or_else(|| s.strip_suffix(".inkcol"))
                    })
                    .context("Expected an imported collection asset")?;
                ensure!(
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid collection asset"
                );
                let open = assets.context("Collection assets unavailable in this runtime")?;
                match open(path)? {
                    CollectionAsset::Stream(stream) => {
                        table.load(stream, self.spare_bytes(), || responder.is_pending(call.id))?
                    }
                    CollectionAsset::Mapped(map) => {
                        table.records.packed = Some(Arc::new(Packed::open(map, &table.definition)?))
                    }
                }
                ensure!(responder.is_pending(call.id), "Cancelled");
            }
            self.tables.insert(id, table);
            return Ok("null".into());
        }
        if call.operation == "close" {
            self.tables.remove(&id);
            return Ok("null".into());
        }
        let spare = self.spare_bytes();
        let table = self.tables.get_mut(&id).context("Collection is closed")?;
        match call.operation.as_str() {
            "save" => {
                let path = packed::path(self.directory.as_deref(), &payload["name"])?;
                table.save(&path, || responder.is_pending(call.id))?;
            }
            "write" => {
                let Value::Array(rows) = payload["rows"].take() else {
                    bail!("Expected rows")
                };
                table.write(rows, payload["insert"] == true, spare)?;
            }
            "remove" => {
                let keys: HashSet<String> = serde_json::from_value(payload["keys"].take())?;
                table.bytes -= table.records.remove(&keys, &table.definition.key);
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
                let total = snapshot.len();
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
                    (1..=512).contains(&limit) && offset <= table.max_rows() as u64,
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

    fn spare_bytes(&self) -> usize {
        MAX_BYTES - self.tables.values().map(|table| table.bytes).sum::<usize>()
    }
}

impl Definition {
    fn record(&self, value: Value, encoded: &mut Vec<u8>) -> Result<(String, Row)> {
        let key = value[&self.key]
            .as_str()
            .context("Collection keys must be strings")?
            .to_owned();
        let search = match self.fields.as_slice() {
            [] => String::new(),
            [field] => value[field].as_str().unwrap_or_default().to_lowercase(),
            fields => fields
                .iter()
                .filter_map(|field| value[field].as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase(),
        };
        // JSON numbers and escaping can change size when sent back to JavaScript.
        encoded.clear();
        serde_json::to_writer(&mut *encoded, &value)?;
        let bytes = encoded.len() + search.len() + key.len() + 64;
        Ok((
            key,
            Row {
                value: Arc::new(value),
                search,
                bytes,
            },
        ))
    }
}

impl Table {
    // Build privately so a failed or cancelled import cannot expose a prefix.
    fn load(
        &mut self,
        input: Box<dyn Read>,
        budget: usize,
        active: impl Fn() -> bool,
    ) -> Result<()> {
        let mut reader = BufReader::with_capacity(64 * 1024, input);
        let mut line = Vec::new();
        let mut encoded = Vec::new();
        let mut bytes = 0;

        for number in 1usize.. {
            if number % 128 == 1 {
                ensure!(active(), "Cancelled");
            }
            line.clear();
            let n = (&mut reader)
                .take(PAGE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            bytes += n;
            ensure!(bytes <= 2 * MAX_BYTES, "Collection asset exceeds 32 MiB");
            ensure!(n <= PAGE_BYTES, "Collection line {number} is too long");
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let value: Value = serde_json::from_slice(&line)
                .with_context(|| format!("Invalid JSON on collection line {number}"))?;
            ensure!(
                value.is_object(),
                "Expected a record on collection line {number}"
            );
            let (key, row) = self.definition.record(value, &mut encoded)?;
            ensure!(
                encoded.len() <= PAGE_BYTES,
                "Collection record {number} is too large"
            );
            self.bytes += row.bytes;
            ensure!(
                self.records.len() < MAX_ROWS && self.bytes <= budget,
                "Collection capacity exceeded"
            );
            ensure!(
                self.records.position(&key).is_none(),
                "Duplicate collection key on line {number}"
            );
            self.records.push(key, row);
        }
        Ok(())
    }

    fn max_rows(&self) -> usize {
        if self.records.packed.is_some() {
            MAX_PACKED
        } else {
            MAX_ROWS
        }
    }

    fn write(&mut self, rows: Vec<Value>, insert: bool, spare: usize) -> Result<()> {
        // Validate and budget the complete patch before mutating any retained row.
        let mut keys = HashSet::new();
        let mut next_size = self.bytes;
        let mut count = self.records.len();
        let mut changes = Vec::with_capacity(rows.len());
        let mut encoded = Vec::new();
        for value in rows {
            let (key, row) = self.definition.record(value, &mut encoded)?;
            ensure!(keys.insert(key.clone()), "Duplicate collection key");
            let index = self.records.position(&key);
            if let Some(index) = index {
                ensure!(!insert, "Duplicate collection key");
                next_size -= self.records.stored(index).map_or(0, |row| row.bytes);
            } else {
                count += 1;
            }
            next_size += row.bytes;
            ensure!(
                count <= self.max_rows() && next_size <= self.bytes + spare,
                "Collection capacity exceeded"
            );
            changes.push((key, index, row));
        }
        for (key, index, row) in changes {
            if self
                .checked_fields
                .as_ref()
                .is_some_and(|fields| !row.supports(fields))
            {
                self.checked_fields = None;
            }
            if let Some(index) = index {
                if let Some((query, order)) = &self.selection {
                    let was_visible = rank(Some(order), index).is_some();
                    let visible = row.search.contains(&query.search);
                    let sort_changed = visible
                        && query.sort.as_ref().is_some_and(|field| {
                            self.records
                                .value(index)
                                .is_none_or(|old| old[field] != row.value[field])
                        });
                    if was_visible != visible || sort_changed {
                        self.selection = None;
                    }
                }
                self.records.replace(index, row);
            } else {
                self.selection = None;
                self.records.push(key, row);
            }
        }
        self.bytes = next_size;
        Ok(())
    }

    fn select(
        &mut self,
        mut query: Query,
        active: impl Fn() -> bool,
    ) -> Result<Option<Arc<Order>>> {
        query.search = query.search.to_lowercase();
        if query.search.is_empty() && query.sort.is_none() {
            return Ok(None);
        }
        if let Some((old, order)) = &self.selection
            && old == &query
        {
            return Ok(Some(order.clone()));
        }
        // Refining a search preserves the existing order, including stable sort ties.
        let prior = self.selection.as_ref().and_then(|(old, order)| {
            (query.sort == old.sort
                && query.descending == old.descending
                && query.search.contains(&old.search))
            .then_some(&order.indices)
        });
        let mut indices = Vec::new();
        for offset in 0..prior.map_or(self.records.len(), Vec::len) {
            let index = prior.map_or(offset, |indices| indices[offset] as usize);
            if offset % 256 == 0 {
                ensure!(active(), "Cancelled");
            }
            if query.search.is_empty()
                || self
                    .records
                    .matches(index, &query.search)
                    .context("Invalid collection search data")?
            {
                indices.push(index as u32);
            }
        }
        if let Some(field) = &query.sort
            && prior.is_none()
        {
            // Decode each sort field once. In particular, don't parse mapped JSON inside comparisons.
            let mut values = Vec::with_capacity(indices.len());
            let mut numbers = None;
            for &index in &indices {
                if values.len() % 256 == 0 {
                    ensure!(active(), "Cancelled");
                }
                let row = self
                    .records
                    .value(index as usize)
                    .context("Invalid collection record")?;
                let v = &row[field];
                ensure!(
                    v.is_string() || v.is_number(),
                    "Sort fields must be strings or numbers"
                );
                ensure!(
                    *numbers.get_or_insert(v.is_number()) == v.is_number(),
                    "Inconsistent sort field types"
                );
                values.push((index, v.clone()));
            }
            values.sort_by(|(_, a), (_, b)| {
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
            for (slot, (index, _)) in indices.iter_mut().zip(values) {
                *slot = index;
            }
        }
        ensure!(active(), "Cancelled");
        // Short results are cheaper to scan on anchor changes than to allocate
        // a reverse index for every source row.
        let mut ranks = Vec::new();
        if indices.len() >= self.records.len().div_ceil(8) {
            ranks.resize(self.records.len(), u32::MAX);
            for (rank, &index) in indices.iter().enumerate() {
                ranks[index as usize] = rank as u32;
            }
        }
        let order = Arc::new(Order { indices, ranks });
        self.selection = Some((query, order.clone()));
        Ok(Some(order))
    }

    fn snapshot(
        &mut self,
        query: Query,
        text_fields: &[String],
        active: impl Fn() -> bool,
    ) -> Result<Option<View>> {
        let order = self.select(query, &active)?;
        if self.checked_fields.as_deref() != Some(text_fields) {
            if self.records.supports(text_fields) {
                self.checked_fields = Some(text_fields.to_vec());
            } else {
                return Ok(None);
            }
        }
        Ok(Some(View {
            key: self.definition.key.clone(),
            records: self.records.clone(),
            order,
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
        let order = self.select(query, active)?;
        let total = order
            .as_ref()
            .map_or(self.records.len(), |o| o.indices.len());
        let start = window.as_ref().map(|window| {
            let last = total.saturating_sub(limit);
            if window.from_end {
                return last;
            }
            let position = window
                .anchor
                .as_ref()
                .and_then(|key| self.records.position(key))
                .and_then(|row| rank(order.as_deref(), row));
            position
                .map_or(offset, |index| index.saturating_sub(window.before))
                .min(last)
        });
        let first = start.unwrap_or(offset);
        let mut bytes = 0;
        let end = (first + limit).min(total);
        let mut items = Vec::with_capacity(end.saturating_sub(first));
        for index in first..end {
            let source = order.as_ref().map_or(index, |o| o.indices[index] as usize);
            let stored = self.records.stored(source);
            if window.is_some() || stored.is_none() {
                bytes += match stored {
                    Some(row) => row.bytes,
                    None => self
                        .records
                        .packed_bytes(source)
                        .context("Invalid collection record")?,
                };
                if window.is_some() && !items.is_empty() && bytes > PAGE_BYTES {
                    break;
                }
                ensure!(
                    bytes <= crate::MAX_MESSAGE_BYTES,
                    "Collection page too large"
                );
            }
            items.push(match stored {
                Some(row) => row.value.clone(),
                None => self
                    .records
                    .mapped_value(source)
                    .context("Invalid collection record")?,
            });
        }
        Ok(serde_json::to_string(&Page {
            items,
            total,
            offset: start,
        })?)
    }
}

impl Row {
    fn supports(&self, fields: &[String]) -> bool {
        fields.iter().all(|field| supports_text(&self.value[field]))
    }
}

// Rich text and JS-specific number formatting need the React renderer.
fn supports_text(value: &Value) -> bool {
    match value {
        Value::Number(n) => n
            .as_i64()
            .is_some_and(|v| v.unsigned_abs() <= 9_007_199_254_740_991),
        Value::Object(_) | Value::Array(_) => false,
        _ => true,
    }
}

struct Order {
    indices: Vec<u32>,
    ranks: Vec<u32>,
}

fn rank(order: Option<&Order>, row: usize) -> Option<usize> {
    let Some(order) = order else { return Some(row) };
    if order.ranks.is_empty() {
        return order.indices.iter().position(|&i| i as usize == row);
    }
    let index = order.ranks[row];
    (index != u32::MAX).then_some(index as usize)
}

struct View {
    key: String,
    records: Records,
    order: Option<Arc<Order>>,
}

impl View {
    fn source(&self, index: usize) -> Option<usize> {
        match &self.order {
            Some(order) => Some(*order.indices.get(index)? as usize),
            None => (index < self.records.len()).then_some(index),
        }
    }
}

impl CollectionRows for View {
    fn len(&self) -> usize {
        self.order
            .as_ref()
            .map_or(self.records.len(), |o| o.indices.len())
    }
    fn key(&self, index: usize) -> Option<&str> {
        self.records.key(self.source(index)?, &self.key)
    }
    fn row(&self, index: usize) -> Option<Arc<Value>> {
        self.records.value(self.source(index)?)
    }
    fn position(&self, key: &str) -> Option<usize> {
        rank(self.order.as_deref(), self.records.position(key)?)
    }
}
