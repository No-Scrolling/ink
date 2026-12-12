//! Read the immutable index written by ink-compiler/src/collection.js.
//! Check ranges on access so opening a catalogue never faults in all its pages.
use super::{Definition, PAGE_BYTES};
use anyhow::{Result, ensure};
use memmap2::Mmap;
use serde::Deserialize;
use serde_json::Value;

pub(super) const MAX_PACKED: usize = 1_000_000;

#[derive(Deserialize)]
struct Header {
    key: String,
    fields: Vec<String>,
    count: usize,
    rich: Vec<String>,
}

pub(super) struct Packed {
    bytes: Mmap,
    index: usize,
    header: Header,
}

impl Packed {
    pub fn open(bytes: Mmap, definition: &Definition) -> Result<Self> {
        ensure!(
            bytes.starts_with(b"INKCOL01") && bytes.len() >= 12,
            "Invalid catalogue"
        );
        let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let index = 12 + size;
        ensure!(
            size <= 1024 * 1024 && index <= bytes.len(),
            "Invalid catalogue header"
        );
        let header: Header = serde_json::from_slice(&bytes[12..index])?;
        ensure!(
            header.count <= MAX_PACKED && index + (header.count + 1) * 16 <= bytes.len(),
            "Invalid catalogue index"
        );
        ensure!(
            header.key == definition.key && header.fields == definition.fields,
            "Collection key and searchFields must match the .inkcollection file"
        );
        Ok(Self {
            bytes,
            index,
            header,
        })
    }

    pub fn len(&self) -> usize {
        self.header.count
    }

    pub fn supports(&self, fields: &[String]) -> bool {
        !fields.iter().any(|field| self.header.rich.contains(field))
    }

    fn word(&self, i: usize, column: usize) -> usize {
        let start = self.index + i * 16 + column;
        u32::from_le_bytes(self.bytes[start..start + 4].try_into().unwrap()) as usize
    }

    fn field(&self, i: usize, column: usize) -> Option<&[u8]> {
        if i >= self.len() {
            return None;
        }
        self.bytes
            .get(self.word(i, column)..self.word(i + 1, column))
    }

    pub fn key(&self, i: usize) -> Option<&str> {
        std::str::from_utf8(self.field(i, 0)?).ok()
    }

    pub fn matches(&self, i: usize, needle: &str) -> Option<bool> {
        Some(
            std::str::from_utf8(self.field(i, 4)?)
                .ok()?
                .contains(needle),
        )
    }

    pub fn encoded_len(&self, i: usize) -> Option<usize> {
        Some(self.field(i, 8)?.len())
    }

    pub fn row(&self, i: usize) -> Option<Value> {
        let encoded = self.field(i, 8)?;
        if encoded.len() > PAGE_BYTES {
            return None;
        }
        let value: Value = serde_json::from_slice(encoded).ok()?;
        (value[&self.header.key].as_str()? == self.key(i)?).then_some(value)
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = (low + high) / 2;
            let row = self.word(mid, 12);
            match self.key(row)?.cmp(key) {
                std::cmp::Ordering::Equal => return Some(row),
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        None
    }
}
