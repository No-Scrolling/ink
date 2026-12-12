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
    sort_index: Option<SortIndex>,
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
                sort_index: None,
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
                table.remove(&keys);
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

    fn remove(&mut self, keys: &HashSet<String>) {
        self.bytes -= self.records.remove(keys, &self.definition.key);
        self.selection = None;
        self.sort_index = None;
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
                let old = std::cell::OnceCell::new();
                let changed = |field: &String| {
                    old.get_or_init(|| self.records.value(index))
                        .as_ref()
                        .is_none_or(|old| old[field] != row.value[field])
                };
                if self
                    .sort_index
                    .as_ref()
                    .is_some_and(|sort| changed(&sort.field))
                {
                    self.sort_index = None;
                }
                if let Some((query, order)) = &self.selection {
                    let was_visible = order.rank(index).is_some();
                    let visible = row.search.contains(&query.search);
                    let sort_changed = visible && query.sort.as_ref().is_some_and(changed);
                    if was_visible != visible || sort_changed {
                        self.selection = None;
                    }
                }
                self.records.replace(index, row);
            } else {
                self.selection = None;
                self.sort_index = None;
                self.records.push(key, row);
            }
        }
        self.bytes = next_size;
        Ok(())
    }

    fn select(&mut self, mut query: Query, active: impl Fn() -> bool) -> Result<Selection> {
        query.search = query.search.to_lowercase();
        if query.search.is_empty() {
            if query.sort.is_none() {
                return Ok(Selection::Source);
            }
            if query.sort.as_ref() == Some(&self.definition.key)
                && self.records.unchanged_keys().is_some()
            {
                ensure!(active(), "Cancelled");
                return Ok(Selection::ByKey {
                    descending: query.descending,
                });
            }
        }
        if let Some((old, order)) = &self.selection
            && old == &query
        {
            return Ok(Selection::Sorted(order.clone()));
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
        let built = match &query.sort {
            Some(field) if prior.is_none() => {
                self.sort(&mut indices, field, query.descending, &active)?
            }
            _ => None,
        };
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
        if built.is_some() {
            self.sort_index = built;
        }
        self.selection = Some((query, order.clone()));
        Ok(Selection::Sorted(order))
    }

    fn sort(
        &self,
        indices: &mut [u32],
        field: &str,
        descending: bool,
        active: impl Fn() -> bool,
    ) -> Result<Option<SortIndex>> {
        if let Some(sort) = self.sort_index.as_ref().filter(|sort| sort.field == field) {
            // Input is in source order. Stable sorting preserves ties in either direction.
            indices.sort_by_key(|&i| {
                let rank = sort.ranks[i as usize];
                if descending { !rank } else { rank }
            });
            return Ok(None);
        }
        #[derive(PartialEq, PartialOrd)]
        enum SortKey {
            Number(f64),
            Text(String),
        }
        // Decode each sort field once. In particular, don't parse mapped JSON inside comparisons.
        let mut values = Vec::with_capacity(indices.len());
        let mut numbers = None;
        for &index in indices.iter() {
            if values.len() % 256 == 0 {
                ensure!(active(), "Cancelled");
            }
            let row = self
                .records
                .value(index as usize)
                .context("Invalid collection record")?;
            let v = &row[field];
            let key = match v {
                Value::Number(n) => SortKey::Number(n.as_f64().unwrap()),
                Value::String(s) => SortKey::Text(s.clone()),
                _ => bail!("Sort fields must be strings or numbers"),
            };
            ensure!(
                *numbers.get_or_insert(v.is_number()) == v.is_number(),
                "Inconsistent sort field types"
            );
            values.push((index, key));
        }
        let compare = |a: &SortKey, b: &SortKey| {
            let result = a.partial_cmp(b).unwrap();
            if descending { result.reverse() } else { result }
        };
        values.sort_by(|(_, a), (_, b)| compare(a, b));
        // Only index a complete sort. Filtered queries may exclude rows with
        // missing or incompatible values, which must still fail a wider sort.
        let built = if values.len() == self.records.len() {
            let mut ranks = vec![0; values.len()];
            let mut rank = 0;
            for (i, (index, value)) in values.iter().enumerate() {
                if i > 0 && values[i - 1].1 != *value {
                    rank = i as u32;
                }
                ranks[*index as usize] = if descending { !rank } else { rank };
            }
            Some(SortIndex {
                field: field.to_owned(),
                ranks,
            })
        } else {
            None
        };
        for (slot, (index, _)) in indices.iter_mut().zip(values) {
            *slot = index;
        }
        Ok(built)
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
        let total = order.len(&self.records);
        let start = window.as_ref().map(|window| {
            let last = total.saturating_sub(limit);
            if window.from_end {
                return last;
            }
            let position = window
                .anchor
                .as_ref()
                .and_then(|key| order.position(&self.records, key));
            position
                .map_or(offset, |index| index.saturating_sub(window.before))
                .min(last)
        });
        let first = start.unwrap_or(offset);
        let mut bytes = 0;
        let end = (first + limit).min(total);
        let mut items = Vec::with_capacity(end.saturating_sub(first));
        for index in first..end {
            let source = order
                .source(&self.records, index)
                .context("Invalid collection index")?;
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

// One rank per source row, shared by equal sort values. Never retain decoded JSON.
struct SortIndex {
    field: String,
    ranks: Vec<u32>,
}

struct Order {
    indices: Vec<u32>,
    ranks: Vec<u32>,
}

impl Order {
    fn rank(&self, row: usize) -> Option<usize> {
        if self.ranks.is_empty() {
            return self.indices.iter().position(|&i| i as usize == row);
        }
        let index = self.ranks[row];
        (index != u32::MAX).then_some(index as usize)
    }
}

enum Selection {
    Source,
    // Saved and bundled collections already have a unique, sorted key column.
    ByKey { descending: bool },
    Sorted(Arc<Order>),
}

impl Selection {
    fn len(&self, records: &Records) -> usize {
        match self {
            Self::Sorted(order) => order.indices.len(),
            _ => records.len(),
        }
    }

    fn source(&self, records: &Records, index: usize) -> Option<usize> {
        match self {
            Self::Source => (index < records.len()).then_some(index),
            Self::ByKey { descending } => {
                let file = records.unchanged_keys()?;
                if index >= file.len() {
                    return None;
                }
                file.sorted_row(if *descending {
                    file.len() - 1 - index
                } else {
                    index
                })
            }
            Self::Sorted(order) => Some(*order.indices.get(index)? as usize),
        }
    }

    fn position(&self, records: &Records, key: &str) -> Option<usize> {
        match self {
            Self::Source => records.position(key),
            Self::ByKey { descending } => {
                let file = records.unchanged_keys()?;
                let rank = file.key_rank(key)?;
                Some(if *descending {
                    file.len() - 1 - rank
                } else {
                    rank
                })
            }
            Self::Sorted(order) => order.rank(records.position(key)?),
        }
    }
}

struct View {
    key: String,
    records: Records,
    order: Selection,
}

impl CollectionRows for View {
    fn len(&self) -> usize {
        self.order.len(&self.records)
    }
    fn key(&self, index: usize) -> Option<&str> {
        self.records
            .key(self.order.source(&self.records, index)?, &self.key)
    }
    fn row(&self, index: usize) -> Option<Arc<Value>> {
        self.records.value(self.order.source(&self.records, index)?)
    }
    fn position(&self, key: &str) -> Option<usize> {
        self.order.position(&self.records, key)
    }
}

#[cfg(test)]
mod tests;
