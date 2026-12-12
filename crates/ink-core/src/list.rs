use std::{collections::HashMap, sync::Arc};

use std::ops::Range;

mod sequence;
use sequence::{Entry, Tree};

#[derive(Clone)]
pub(super) struct ListPagination {
    // React compatibility permits another request after populated data is cleared.
    react_window: bool,
    first_requested: Option<(usize, Option<String>)>,
    last_requested: Option<(usize, Option<String>)>,
}

impl ListPagination {
    pub fn new(react_window: bool) -> Self {
        Self {
            react_window,
            first_requested: None,
            last_requested: None,
        }
    }

    pub fn requests(
        &mut self,
        rows: &ListRows,
        start: usize,
        near_end: bool,
        more: bool,
        older: bool,
    ) -> (bool, bool) {
        let last = (rows.len(), rows.last().map(str::to_owned));
        let load_more = more
            && near_end
            && (self.react_window || rows.len() != 0 || self.last_requested.is_none())
            && self.last_requested.as_ref() != Some(&last);
        if load_more {
            self.last_requested = Some(last);
        }
        let first = (rows.len(), rows.key(0).map(str::to_owned));
        let load_older = older
            && start <= 8
            && (self.react_window || rows.len() != 0 || self.first_requested.is_none())
            && self.first_requested.as_ref() != Some(&first);
        if load_older {
            self.first_requested = Some(first);
        }
        (load_more, load_older)
    }
}

#[derive(Clone)]
pub(super) struct RowVersion {
    pub key: Arc<str>,
    pub revision: u64,
}

impl Entry for RowVersion {
    type Summary = ();
    fn summary(&self) {}
    fn combine(_: (), _: ()) {}
}

#[derive(Clone, Debug, Default)]
pub(super) struct NativeOrder(Tree<RowVersion>);

impl PartialEq for NativeOrder {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl NativeOrder {
    pub fn new(rows: &[RowVersion]) -> Self {
        Self(Tree::new(rows))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn get(&self, index: usize) -> Option<&RowVersion> {
        self.0.get(index)
    }
    pub fn iter(&self) -> impl Iterator<Item = &RowVersion> {
        self.0.iter()
    }
    pub fn set(&mut self, index: usize, row: RowVersion) {
        self.0.set(index, row);
    }
    pub fn splice(&mut self, range: Range<usize>, rows: &[RowVersion]) {
        self.0.splice(range, rows);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum ListRows {
    React {
        keys: Arc<[String]>,
        versions: Arc<[u64]>,
    },
    // Collections keep their full order on the worker. Only mounted keys
    // are needed here to anchor scrolling across live edits.
    Window {
        total: usize,
        start: usize,
        keys: Arc<[String]>,
    },
    Native(NativeOrder),
}

impl Default for ListRows {
    fn default() -> Self {
        Self::Native(NativeOrder::default())
    }
}

impl ListRows {
    pub fn len(&self) -> usize {
        match self {
            Self::Window { total, .. } => *total,
            Self::React { keys, .. } => keys.len(),
            Self::Native(order) => order.len(),
        }
    }

    pub fn key(&self, index: usize) -> Option<&str> {
        match self {
            Self::Window { start, keys, .. } => keys.get(index.checked_sub(*start)?).map(String::as_str),
            Self::React { keys, .. } => keys.get(index).map(String::as_str),
            Self::Native(order) => order.get(index).map(|row| &*row.key),
        }
    }

    pub fn last(&self) -> Option<&str> {
        self.len().checked_sub(1).and_then(|index| self.key(index))
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        match self {
            Self::Window { start, keys, .. } => keys.iter().position(|candidate| candidate == key).map(|i| start + i),
            Self::React { keys, .. } => keys.iter().position(|candidate| candidate == key),
            Self::Native(order) => order.iter().position(|row| &*row.key == key),
        }
    }

    fn version(&self, index: usize) -> Option<(Arc<str>, u64)> {
        Some(match self {
            Self::Window { .. } => return None,
            Self::React { keys, versions } => (Arc::from(keys[index].as_str()), versions[index]),
            Self::Native(order) => {
                let row = order.get(index).expect("measured row is in range");
                (row.key.clone(), row.revision)
            }
        })
    }

    fn versions(&self) -> impl Iterator<Item = (&str, u64)> {
        let (flat, native) = match self {
            Self::Window { .. } => (None, None),
            Self::React { keys, versions } => (Some(keys.iter().zip(versions.iter())), None),
            Self::Native(order) => (None, Some(order.iter())),
        };
        flat.into_iter()
            .flatten()
            .map(|(key, version)| (key.as_str(), *version))
            .chain(
                native
                    .into_iter()
                    .flatten()
                    .map(|row| (&*row.key, row.revision)),
            )
    }
}

#[derive(Clone)]
pub(super) struct ListSplice {
    pub range: Range<usize>,
    pub inserted: Vec<RowVersion>,
}

impl ListSplice {
    pub fn map_anchor(&self, index: Option<usize>, key: &str) -> Option<usize> {
        match index {
            Some(index) if index < self.range.start => Some(index),
            Some(index) if index >= self.range.end => {
                Some(index - self.range.len() + self.inserted.len())
            }
            _ => self.inserted.iter()
                .position(|row| &*row.key == key)
                .map(|offset| self.range.start + offset),
        }
    }
}

#[derive(Clone)]
pub(super) struct ListEdit {
    pub previous: u64,
    pub revision: u64,
    pub splice: Option<ListSplice>,
    pub removed: Vec<RowVersion>,
    pub changed: Vec<(usize, RowVersion)>,
}

#[derive(Clone, Default)]
pub(super) struct ListMetrics {
    pub rows: ListRows,
    pub mounted: Range<usize>,
    widths: Vec<HeightIndex>,
    active_width: usize,
    gap: f32,
    initial_estimate: f32,
    pub revision: u64,
    pub follow_end: bool,
    reset_versions: bool,
    pending: Vec<ListEdit>,
}

#[derive(Clone)]
struct HeightIndex {
    width: u32,
    measured: HashMap<Arc<str>, (u64, f32)>,
    rows: Tree<Option<f32>>,
}

impl HeightIndex {
    fn new(width: u32, len: usize) -> Self {
        Self {
            width,
            measured: HashMap::new(),
            rows: Tree::repeat(None, len),
        }
    }

    fn rebuild(&mut self, order: &ListRows, current: &HashMap<&str, u64>) {
        self.measured
            .retain(|key, (version, _)| current.get(&**key) == Some(version));
        let measured: Vec<_> = order
            .versions()
            .map(|(key, _)| self.measured.get(key).map(|(_, height)| *height))
            .collect();
        self.rows = Tree::new(&measured);
    }
}

impl Entry for Option<f32> {
    // Unmeasured rows use the current estimate without rewriting their offsets.
    type Summary = (f64, usize);

    fn summary(&self) -> Self::Summary {
        self.map_or((0.0, 0), |height| (f64::from(height), 1))
    }

    fn combine(
        (left, measured_left): Self::Summary,
        (right, measured_right): Self::Summary,
    ) -> Self::Summary {
        (left + right, measured_left + measured_right)
    }
}

impl ListMetrics {
    #[cfg(target_arch = "wasm32")]
    pub fn reset_versions(&mut self) {
        self.reset_versions = true;
    }

    pub fn queue_edit(&mut self, edit: ListEdit) {
        if !self.widths.is_empty()
            && !self.reset_versions
            && self
                .pending
                .last()
                .map_or(self.revision, |last| last.revision)
                == edit.previous
        {
            self.pending.push(edit);
        } else {
            self.pending.clear();
        }
    }

    pub fn anchor_hint(&self, index: usize, key: &str) -> Option<usize> {
        self.pending.iter()
            .filter_map(|edit| edit.splice.as_ref())
            .fold(Some(index), |index, splice| splice.map_anchor(index, key))
    }

    pub fn pending_revision(&self) -> Option<u64> {
        self.pending.last().map(|edit| edit.revision)
    }

    fn apply_edits(&mut self, edits: Vec<ListEdit>) {
        for edit in edits {
            for index in &mut self.widths {
                for row in edit
                    .removed
                    .iter()
                    .chain(edit.changed.iter().map(|(_, row)| row))
                {
                    index.measured.remove(&row.key);
                }
                if let Some(splice) = &edit.splice {
                    index
                        .rows
                        .splice(splice.range.clone(), &vec![None; splice.inserted.len()]);
                }
                for (row, _) in &edit.changed {
                    if index.rows.get(*row).is_some_and(Option::is_some) {
                        index.rows.set(*row, None);
                    }
                }
            }
        }
    }

    pub fn prepare(
        &mut self,
        rows: &ListRows,
        revision: u64,
        width: f32,
        gap: f32,
        initial_estimate: f32,
    ) {
        if let ListRows::Window { .. } = rows {
            // Pages of one query share measured offsets. A different query
            // can move any key, so start with unmeasured rows in that case.
            if self.revision != revision || self.rows.len() != rows.len()
                || !matches!(self.rows, ListRows::Window { .. }) || self.reset_versions
            {
                self.widths.clear();
                self.reset_versions = false;
            }
            self.rows = rows.clone();
            self.revision = revision;
        } else if self.widths.is_empty() || self.revision != revision || self.reset_versions {
            let edits = std::mem::take(&mut self.pending);
            self.rows = rows.clone();
            if !self.reset_versions && edits.last().is_some_and(|edit| edit.revision == revision) {
                self.apply_edits(edits);
            } else {
                if self.reset_versions {
                    self.widths.clear();
                    self.reset_versions = false;
                } else if !self.widths.is_empty() {
                    let current = self.rows.versions().collect();
                    for index in &mut self.widths {
                        index.rebuild(&self.rows, &current);
                    }
                }
            }
            self.revision = revision;
        }
        self.gap = gap;
        self.initial_estimate = initial_estimate;
        let width = width.to_bits();
        self.active_width =
            if let Some(index) = self.widths.iter().position(|index| index.width == width) {
                index
            } else {
                if self.widths.len() == 2 {
                    self.widths.remove(0);
                }
                self.widths.push(HeightIndex::new(width, self.rows.len()));
                self.widths.len() - 1
            };
    }

    pub fn measure(&mut self, row: usize, height: f32) {
        let index = &mut self.widths[self.active_width];
        if index.rows.get(row) != Some(&Some(height)) {
            if let Some((key, revision)) = self.rows.version(row) {
                index.measured.insert(key, (revision, height));
            }
            index.rows.set(row, Some(height));
        }
    }

    fn estimate(&self) -> f64 {
        let (sum, count) = self.widths[self.active_width].rows.summary();
        if count == 0 {
            f64::from(self.initial_estimate)
        } else {
            sum / count as f64
        }
    }

    fn estimated_offset(&self, row: usize, (sum, count): (f64, usize), estimate: f64) -> f32 {
        (sum + (row - count) as f64 * estimate
            + row.min(self.rows.len().saturating_sub(1)) as f64 * f64::from(self.gap))
            as f32
    }

    pub fn offset(&self, row: usize) -> f32 {
        self.estimated_offset(
            row,
            self.widths[self.active_width].rows.prefix(row),
            self.estimate(),
        )
    }

    pub fn total(&self) -> f32 {
        self.offset(self.rows.len())
    }

    pub fn index_at(&self, offset: f32) -> usize {
        let estimate = self.estimate();
        self.widths[self.active_width]
            .rows
            .partition_point(|row, sum| self.estimated_offset(row, sum, estimate) <= offset)
            .min(self.rows.len().saturating_sub(1))
    }

    // Refill the two-screen window only when less than one screen remains.
    pub fn has_scroll_buffer(&self, offset: f32, height: f32) -> bool {
        (self.mounted.start == 0 || self.offset(self.mounted.start) <= offset - height)
            && (self.mounted.end == self.rows.len() || self.offset(self.mounted.end) >= offset + 2.0 * height)
    }

    pub fn window(&self, offset: f32, height: f32) -> (usize, usize) {
        let start = self.index_at((offset - height * super::SCROLL_OVERSCAN).max(0.0));
        let end = (self.index_at(offset + height * (1.0 + super::SCROLL_OVERSCAN)) + 1)
            .min(self.rows.len());
        (start, end)
    }
}
