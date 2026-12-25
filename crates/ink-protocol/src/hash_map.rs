//! A hash map whose table is the same code for every type, so that each use of it
//! adds little to an app. Entries lie in a `Vec`, in the order they were added
//! until one is removed, and the table holds their positions.

use std::{
    borrow::Borrow,
    hash::{BuildHasher, Hash},
    ops::Index,
};

use rustc_hash::FxBuildHasher;

#[derive(Clone, Copy, Default)]
struct Slot {
    hash: u32,
    /// The entry's position plus one, or zero for an empty slot.
    entry: u32,
}

/// Open addressing with linear probing, never more than half full.
#[derive(Clone, Default)]
struct Table {
    slots: Vec<Slot>,
}

impl Table {
    #[inline(always)]
    fn find(&self, hash: u32, mut equals: impl FnMut(usize) -> bool) -> Option<usize> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut at = hash as usize & mask;
        loop {
            let slot = self.slots[at];
            if slot.entry == 0 {
                return None;
            }
            if slot.hash == hash && equals(slot.entry as usize - 1) {
                return Some(at);
            }
            at = (at + 1) & mask;
        }
    }

    #[inline(always)]
    fn entry(&self, slot: usize) -> usize {
        self.slots[slot].entry as usize - 1
    }

    fn place(slots: &mut [Slot], slot: Slot) {
        let mask = slots.len() - 1;
        let mut at = slot.hash as usize & mask;
        while slots[at].entry != 0 {
            at = (at + 1) & mask;
        }
        slots[at] = slot;
    }

    #[inline(never)]
    fn resize(&mut self, entries: usize) {
        let size = (entries * 2).next_power_of_two().max(8);
        if size <= self.slots.len() {
            return;
        }
        let old = std::mem::replace(&mut self.slots, vec![Slot::default(); size]);
        for slot in old.into_iter().filter(|slot| slot.entry != 0) {
            Self::place(&mut self.slots, slot);
        }
    }

    /// Adds the entry at `position`, the last one.
    #[inline(never)]
    fn add(&mut self, hash: u32, position: usize) {
        if (position + 1) * 2 > self.slots.len() {
            self.resize(position + 1);
        }
        Self::place(&mut self.slots, Slot { hash, entry: u32::try_from(position + 1).expect("map is too large") });
    }

    /// Points the slot of the entry at `from`, which has this hash, to `to`.
    #[inline(never)]
    fn renumber(&mut self, hash: u32, from: usize, to: usize) {
        let slot = self.find(hash, |entry| entry == from).expect("entry without a slot");
        self.slots[slot].entry = to as u32 + 1;
    }

    #[inline(never)]
    fn remove(&mut self, mut hole: usize) {
        let mask = self.slots.len() - 1;
        let mut at = hole;
        loop {
            at = (at + 1) & mask;
            let slot = self.slots[at];
            if slot.entry == 0 {
                break;
            }
            // A later slot fills the hole unless its probe starts after it.
            if at.wrapping_sub(slot.hash as usize) & mask >= at.wrapping_sub(hole) & mask {
                self.slots[hole] = slot;
                hole = at;
            }
        }
        self.slots[hole] = Slot::default();
    }

    /// Follows entries that moved up to close the gaps left by the ones not `kept`.
    #[inline(never)]
    fn compact(&mut self, kept: &[bool]) {
        let mut next = 0;
        let positions: Vec<u32> = kept.iter().map(|&kept| if kept { next += 1; next } else { 0 }).collect();
        let size = self.slots.len();
        let old = std::mem::replace(&mut self.slots, vec![Slot::default(); size]);
        for slot in old.into_iter().filter(|slot| slot.entry != 0) {
            let entry = positions[slot.entry as usize - 1];
            if entry != 0 {
                Self::place(&mut self.slots, Slot { entry, ..slot });
            }
        }
    }

    fn clear(&mut self) {
        self.slots.fill(Slot::default());
    }
}

#[derive(Clone)]
pub struct HashMap<K, V, S = FxBuildHasher> {
    table: Table,
    entries: Vec<(K, V)>,
    hasher: S,
}

pub type FxHashMap<K, V> = HashMap<K, V>;

impl<K, V, S: Default> Default for HashMap<K, V, S> {
    fn default() -> Self {
        Self { table: Table::default(), entries: Vec::new(), hasher: S::default() }
    }
}

impl<K: Hash + Eq, V, S: BuildHasher> HashMap<K, V, S> {
    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        let mut table = Table::default();
        if capacity != 0 {
            table.resize(capacity);
        }
        Self { table, entries: Vec::with_capacity(capacity), hasher }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline(always)]
    fn hash<Q: Hash + ?Sized>(&self, key: &Q) -> u32 {
        self.hasher.hash_one(key) as u32
    }

    #[inline(always)]
    fn slot<Q: Hash + Eq + ?Sized>(&self, hash: u32, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        self.table.find(hash, |entry| self.entries[entry].0.borrow() == key)
    }

    #[inline]
    fn position<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        self.slot(self.hash(key), key).map(|slot| self.table.entry(slot))
    }

    #[inline]
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.position(key).map(|position| &self.entries[position].1)
    }

    #[inline]
    pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        self.position(key).map(|position| &mut self.entries[position].1)
    }

    #[inline]
    pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.position(key).is_some()
    }

    fn push(&mut self, hash: u32, key: K, value: V) -> &mut V {
        self.table.add(hash, self.entries.len());
        self.entries.push((key, value));
        &mut self.entries.last_mut().unwrap().1
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = self.hash(&key);
        match self.slot(hash, &key) {
            Some(slot) => Some(std::mem::replace(&mut self.entries[self.table.entry(slot)].1, value)),
            None => {
                self.push(hash, key, value);
                None
            }
        }
    }

    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let slot = self.slot(self.hash(key), key)?;
        let position = self.table.entry(slot);
        self.table.remove(slot);
        let last = self.entries.len() - 1;
        if position != last {
            let hash = self.hash(&self.entries[last].0);
            self.table.renumber(hash, last, position);
        }
        Some(self.entries.swap_remove(position).1)
    }

    pub fn entry(&mut self, key: K) -> Entry<'_, K, V, S> {
        Entry { map: self, key }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &mut V) -> bool) {
        let mut kept = Vec::with_capacity(self.entries.len());
        self.entries.retain_mut(|(key, value)| {
            let keep = keep(key, value);
            kept.push(keep);
            keep
        });
        if self.entries.len() != kept.len() {
            self.table.compact(&kept);
        }
    }

    pub fn clear(&mut self) {
        self.table.clear();
        self.entries.clear();
    }

    pub fn iter(&self) -> Iter<'_, K, V> {
        self.entries.iter().map(|(key, value)| (key, value))
    }

    pub fn keys(&self) -> impl ExactSizeIterator<Item = &K> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl ExactSizeIterator<Item = &V> {
        self.entries.iter().map(|(_, value)| value)
    }

    pub fn values_mut(&mut self) -> impl ExactSizeIterator<Item = &mut V> {
        self.entries.iter_mut().map(|(_, value)| value)
    }
}

pub type Iter<'a, K, V> = std::iter::Map<std::slice::Iter<'a, (K, V)>, fn(&'a (K, V)) -> (&'a K, &'a V)>;

pub struct Entry<'a, K, V, S> {
    map: &'a mut HashMap<K, V, S>,
    key: K,
}

impl<'a, K: Hash + Eq, V, S: BuildHasher> Entry<'a, K, V, S> {
    pub fn or_insert_with(self, value: impl FnOnce() -> V) -> &'a mut V {
        let hash = self.map.hash(&self.key);
        match self.map.slot(hash, &self.key) {
            Some(slot) => {
                let position = self.map.table.entry(slot);
                &mut self.map.entries[position].1
            }
            None => self.map.push(hash, self.key, value()),
        }
    }

    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }
}

impl<K: Hash + Eq + Borrow<Q>, Q: Hash + Eq + ?Sized, V, S: BuildHasher> Index<&Q> for HashMap<K, V, S> {
    type Output = V;

    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry for key")
    }
}

impl<'a, K: Hash + Eq, V, S: BuildHasher> IntoIterator for &'a HashMap<K, V, S> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K, V, S> IntoIterator for HashMap<K, V, S> {
    type Item = (K, V);
    type IntoIter = std::vec::IntoIter<(K, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<K: Hash + Eq, V, S: BuildHasher> Extend<(K, V)> for HashMap<K, V, S> {
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, items: T) {
        for (key, value) in items {
            self.insert(key, value);
        }
    }
}

impl<K: Hash + Eq, V, S: BuildHasher + Default> FromIterator<(K, V)> for HashMap<K, V, S> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(items: T) -> Self {
        let mut map = Self::default();
        map.extend(items);
        map
    }
}

#[derive(Clone)]
pub struct FxHashSet<K>(FxHashMap<K, ()>);

impl<K> Default for FxHashSet<K> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

impl<K: Hash + Eq> FxHashSet<K> {
    pub fn with_capacity_and_hasher(capacity: usize, hasher: FxBuildHasher) -> Self {
        Self(FxHashMap::with_capacity_and_hasher(capacity, hasher))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the value was not there before.
    pub fn insert(&mut self, key: K) -> bool {
        self.0.insert(key, ()).is_none()
    }

    pub fn contains<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.0.contains_key(key)
    }

    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.0.remove(key).is_some()
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.0.retain(|key, _| keep(key));
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &K> {
        self.0.keys()
    }
}

impl<'a, K: Hash + Eq> IntoIterator for &'a FxHashSet<K> {
    type Item = &'a K;
    type IntoIter = std::iter::Map<std::slice::Iter<'a, (K, ())>, fn(&'a (K, ())) -> &'a K>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.entries.iter().map(|(key, _)| key)
    }
}

impl<K: Hash + Eq> FromIterator<K> for FxHashSet<K> {
    fn from_iter<T: IntoIterator<Item = K>>(items: T) -> Self {
        let mut set = Self::default();
        for item in items {
            set.insert(item);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasherDefault, Hasher};

    /// Gives only sixteen hashes, so that probe chains are long and wrap around the table.
    #[derive(Default)]
    struct Colliding(u64);

    impl Hasher for Colliding {
        fn finish(&self) -> u64 {
            (self.0 % 16).wrapping_sub(3)
        }

        fn write(&mut self, bytes: &[u8]) {
            self.0 += bytes.iter().map(|&byte| byte as u64).sum::<u64>();
        }
    }

    fn matches_the_standard_map<S: BuildHasher + Default>() {
        let mut map = HashMap::<u64, u64, S>::default();
        let mut expected = std::collections::HashMap::new();
        let mut random = 1_u64;
        for step in 0..20_000 {
            random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let key = (random >> 33) % 96;
            match (random >> 20) % 16 {
                0..=5 => assert_eq!(map.insert(key, step), expected.insert(key, step)),
                6..=10 => assert_eq!(map.remove(&key), expected.remove(&key)),
                11 => assert_eq!(*map.entry(key).or_insert_with(|| step), *expected.entry(key).or_insert(step)),
                12 => {
                    map.retain(|&other, _| other % 5 != key % 5);
                    expected.retain(|&other, _| other % 5 != key % 5);
                }
                13 if step % 97 == 0 => {
                    map.clear();
                    expected.clear();
                }
                _ => assert_eq!(map.get(&key), expected.get(&key)),
            }
            assert_eq!(map.len(), expected.len());
        }
        for key in 0..96 {
            assert_eq!(map.get(&key), expected.get(&key));
        }
        assert_eq!(map.iter().map(|(&key, &value)| (key, value)).collect::<std::collections::HashMap<_, _>>(), expected);
    }

    #[test]
    fn keeps_what_the_standard_map_keeps() {
        matches_the_standard_map::<FxBuildHasher>();
        matches_the_standard_map::<BuildHasherDefault<Colliding>>();
    }
}
