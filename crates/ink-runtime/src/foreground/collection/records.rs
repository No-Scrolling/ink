use super::{Row, packed::Packed};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const PAGE: usize = 256;

// Snapshots share unchanged pages. File-backed rows keep their physical indices
// across deletions so an edit never rewrites the catalogue.
#[derive(Clone, Default)]
pub(super) struct Records {
    pub packed: Option<Arc<Packed>>,
    removed: Arc<Vec<usize>>,
    changes: Arc<HashMap<usize, Row>>,
    pages: Vec<Arc<Vec<Row>>>,
    positions: Arc<HashMap<String, usize>>,
}

impl Records {
    fn base_len(&self) -> usize {
        self.packed.as_ref().map_or(0, |file| file.len()) - self.removed.len()
    }

    pub fn unchanged_keys(&self) -> Option<&Packed> {
        // Replacements are looked up by key and cannot change it. Even a
        // delete followed by an append of the same key moves its position.
        if self.removed.is_empty() && self.positions.is_empty() {
            self.packed.as_deref()
        } else {
            None
        }
    }

    pub fn len(&self) -> usize {
        self.base_len() + self.positions.len()
    }

    pub(super) fn physical(&self, index: usize) -> usize {
        // Binary search for the number of holes preceding this logical row.
        let (mut low, mut high) = (0, self.removed.len());
        while low < high {
            let mid = (low + high) / 2;
            if self.removed[mid] - mid <= index {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        index + low
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        if let Some(index) = self.positions.get(key) {
            return Some(self.base_len() + index);
        }
        let index = self.packed.as_ref()?.position(key)?;
        self.removed
            .binary_search(&index)
            .err()
            .map(|skipped| index - skipped)
    }

    pub fn key<'a>(&'a self, index: usize, key: &str) -> Option<&'a str> {
        if index < self.base_len() {
            return self.packed.as_ref()?.key(self.physical(index));
        }
        self.stored(index)?.value[key].as_str()
    }

    pub fn stored(&self, index: usize) -> Option<&Row> {
        if let Some(i) = index.checked_sub(self.base_len()) {
            return self.pages.get(i / PAGE)?.get(i % PAGE);
        }
        self.changes.get(&self.physical(index))
    }

    pub fn packed_bytes(&self, index: usize) -> Option<usize> {
        self.packed.as_ref()?.encoded_len(self.physical(index))
    }

    pub fn value(&self, index: usize) -> Option<Arc<Value>> {
        if let Some(row) = self.stored(index) {
            return Some(row.value.clone());
        }
        self.mapped_value(index)
    }

    pub fn mapped_value(&self, index: usize) -> Option<Arc<Value>> {
        Some(Arc::new(self.packed.as_ref()?.row(self.physical(index))?))
    }

    pub fn matches(&self, index: usize, needle: &str) -> Option<bool> {
        if let Some(row) = self.stored(index) {
            return Some(row.search.contains(needle));
        }
        self.packed.as_ref()?.matches(self.physical(index), needle)
    }

    pub fn push(&mut self, key: String, row: Row) {
        let index = self.positions.len();
        Arc::make_mut(&mut self.positions).insert(key, index);
        if index.is_multiple_of(PAGE) {
            self.pages.push(Arc::new(Vec::with_capacity(PAGE)));
        }
        Arc::make_mut(&mut self.pages[index / PAGE]).push(row);
    }

    pub fn replace(&mut self, index: usize, row: Row) {
        if let Some(i) = index.checked_sub(self.base_len()) {
            Arc::make_mut(&mut self.pages[i / PAGE])[i % PAGE] = row;
        } else {
            let physical = self.physical(index);
            Arc::make_mut(&mut self.changes).insert(physical, row);
        }
    }

    pub fn remove(&mut self, keys: &HashSet<String>, field: &str) -> usize {
        let mut released = 0;
        if let Some(file) = &self.packed {
            let removed = Arc::make_mut(&mut self.removed);
            for index in keys.iter().filter_map(|key| file.position(key)) {
                removed.push(index);
                if let Some(row) = Arc::make_mut(&mut self.changes).remove(&index) {
                    released += row.bytes;
                }
            }
            removed.sort_unstable();
            removed.dedup();
        }
        if keys.iter().any(|key| self.positions.contains_key(key)) {
            self.positions = Arc::default();
            for page in std::mem::take(&mut self.pages) {
                for row in Arc::unwrap_or_clone(page) {
                    let key = row.value[field].as_str().unwrap();
                    if keys.contains(key) {
                        released += row.bytes;
                    } else {
                        self.push(key.to_owned(), row);
                    }
                }
            }
        }
        released
    }

    pub fn stored_rows(&self) -> impl Iterator<Item = &Row> {
        self.changes
            .values()
            .chain(self.pages.iter().flat_map(|page| page.iter()))
    }

    pub fn supports(&self, fields: &[String]) -> bool {
        self.packed
            .as_ref()
            .is_none_or(|file| file.supports(fields))
            && self.stored_rows().all(|row| row.supports(fields))
    }
}
