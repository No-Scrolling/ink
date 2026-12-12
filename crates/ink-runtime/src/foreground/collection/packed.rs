//! Bundle catalogues and saved collections share the immutable index from ink-compiler/src/collection.js.
//! Check ranges on access so opening a catalogue never faults in all its pages.
use super::{Definition, PAGE_BYTES, Table};
use anyhow::{Context, Result, ensure};
use memmap2::Mmap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufWriter, ErrorKind, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(super) const MAX_PACKED: usize = 1_000_000;

#[derive(Deserialize, Serialize)]
struct Header {
    key: String,
    fields: Vec<String>,
    count: usize,
    rich: BTreeSet<String>,
}

pub(super) struct Packed {
    bytes: Mmap,
    index: usize,
    header: Header,
}

impl Packed {
    pub fn restore(path: &Path, definition: &Definition) -> Result<Option<Self>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let size = file.metadata()?.len();
        ensure!(
            (28..=540 * 1024 * 1024).contains(&size),
            "Invalid catalogue size"
        );
        // Writers only publish by rename. Open readers keep the old immutable inode.
        let bytes = unsafe { Mmap::map(&file)? };
        Ok(Some(Self::open(bytes, definition)?))
    }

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
            "Collection key and searchFields must match the catalogue"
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

    pub fn sorted_row(&self, rank: usize) -> Option<usize> {
        if rank >= self.len() {
            return None;
        }
        let row = self.word(rank, 12);
        (row < self.len()).then_some(row)
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        self.sorted_row(self.key_rank(key)?)
    }

    pub fn key_rank(&self, key: &str) -> Option<usize> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = (low + high) / 2;
            let row = self.word(mid, 12);
            match self.key(row)?.cmp(key) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        None
    }
}

pub(super) fn path(directory: Option<&Path>, name: &Value) -> Result<PathBuf> {
    let directory = directory.context("Collection storage unavailable")?;
    let name = name.as_str().context("Expected a collection name")?;
    ensure!(
        (1..=128).contains(&name.len())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
        "Invalid collection name"
    );
    Ok(directory.join(format!("{name}.inkcol")))
}

impl Table {
    pub(super) fn save(&self, path: &Path, active: impl Fn() -> bool) -> Result<()> {
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory)?;
        // All runtimes in this app share one staging file. A failed save never
        // replaces the previous snapshot, and a crash leaves at most one orphan.
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("write.lock"))?;
        lock.lock()?;
        let draft = directory.join("collection.partial");
        let publish = || -> Result<()> {
            ensure!(active(), "Cancelled");
            let mut output = BufWriter::with_capacity(64 * 1024, File::create(&draft)?);
            self.pack(&mut output, &active)?;
            output.flush()?;
            output.get_ref().sync_all()?;
            ensure!(active(), "Cancelled");
            fs::rename(&draft, path)?;
            Ok(())
        };
        let result = publish();
        if result.is_err() {
            let _ = fs::remove_file(draft);
        }
        result
    }

    fn pack(&self, output: &mut BufWriter<File>, active: impl Fn() -> bool) -> Result<()> {
        let records = &self.records;
        let count = records.len();
        let mut rich = records
            .packed
            .as_ref()
            .map(|file| file.header.rich.clone())
            .unwrap_or_default();
        for (i, row) in records.stored_rows().enumerate() {
            if i % 256 == 0 {
                ensure!(active(), "Cancelled");
            }
            for (field, value) in row
                .value
                .as_object()
                .context("Expected a collection record")?
            {
                if !super::supports_text(value) {
                    rich.insert(field.clone());
                }
            }
        }
        let header = serde_json::to_vec(&Header {
            key: self.definition.key.clone(),
            fields: self.definition.fields.clone(),
            count,
            rich,
        })?;
        ensure!(
            header.len() <= 1024 * 1024,
            "Collection metadata exceeds 1 MiB"
        );
        output.write_all(b"INKCOL01")?;
        output.write_all(&(header.len() as u32).to_le_bytes())?;
        output.write_all(&header)?;
        let start = 12 + header.len();
        let data = start + (count + 1) * 16;
        output.seek(SeekFrom::Start(data as u64))?;
        let mut index = vec![[0_u32; 4]; count + 1];
        let mut cursor = data;
        let mut encoded = Vec::new();
        let existing = records.unchanged_keys();
        let mut keys = Vec::with_capacity(if existing.is_some() { 0 } else { count });
        // Stream all three columns. Unchanged mapped rows never need to be decoded.
        for column in 0..3 {
            for (i, entry) in index[..count].iter_mut().enumerate() {
                if i % 256 == 0 {
                    ensure!(active(), "Cancelled");
                }
                let bytes = if column == 0 {
                    let key = records
                        .key(i, &self.definition.key)
                        .context("Invalid collection key")?;
                    if existing.is_none() {
                        keys.push((key, i as u32));
                    }
                    key.as_bytes()
                } else if let Some(row) = records.stored(i) {
                    if column == 1 {
                        row.search.as_bytes()
                    } else {
                        encoded.clear();
                        serde_json::to_writer(&mut encoded, &row.value)?;
                        encoded.as_slice()
                    }
                } else {
                    records
                        .packed
                        .as_ref()
                        .and_then(|file| file.field(records.physical(i), column * 4))
                        .context("Invalid collection data")?
                };
                ensure!(
                    column != 2 || bytes.len() <= PAGE_BYTES,
                    "Collection record is too large"
                );
                entry[column] = cursor as u32;
                cursor += bytes.len();
                ensure!(
                    cursor - data <= 512 * 1024 * 1024,
                    "Collection data exceeds 512 MiB"
                );
                output.write_all(bytes)?;
            }
            index[count][column] = cursor as u32;
        }
        ensure!(active(), "Cancelled");
        if let Some(file) = existing {
            // Validate the permutation in linear time before reusing it. Strict
            // ordering of count in-range entries also proves uniqueness.
            let mut previous = None;
            for (i, entry) in index[..count].iter_mut().enumerate() {
                if i % 256 == 0 {
                    ensure!(active(), "Cancelled");
                }
                let row = file.word(i, 12);
                let key = file.key(row).context("Invalid collection key index")?;
                ensure!(
                    previous.is_none_or(|last| last < key),
                    "Invalid collection key order"
                );
                previous = Some(key);
                entry[3] = row as u32;
            }
        } else {
            keys.sort_unstable_by_key(|(key, _)| *key);
            ensure!(
                keys.windows(2).all(|pair| pair[0].0 != pair[1].0),
                "Duplicate collection key"
            );
            for (entry, (_, i)) in index.iter_mut().zip(keys) {
                entry[3] = i;
            }
        }
        output.seek(SeekFrom::Start(start as u64))?;
        for word in index.into_iter().flatten() {
            output.write_all(&word.to_le_bytes())?;
        }
        Ok(())
    }
}
