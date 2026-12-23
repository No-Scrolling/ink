//! An element's properties, which native code knows by number.
use std::fmt;

use crate::{Map, Value};

/// Every property that native code reads. The compiler numbers them in the same order.
const NAMES: &[&str] = &include!("props.json");

/// The names one after another, each behind its length.
static TEXT: [u8; TEXT_LENGTH] = {
    let mut text = [0; TEXT_LENGTH];
    let (mut at, mut index) = (0, 0);
    while index < NAMES.len() {
        let name = NAMES[index].as_bytes();
        text[at] = name.len() as u8;
        let mut byte = 0;
        while byte < name.len() {
            text[at + 1 + byte] = name[byte];
            byte += 1;
        }
        at += 1 + name.len();
        index += 1;
    }
    text
};

const TEXT_LENGTH: usize = {
    let (mut length, mut index) = (0, 0);
    while index < NAMES.len() {
        length += 1 + NAMES[index].len();
        index += 1;
    }
    length
};

/// The name of a property. `prop!` finds the number while Rust compiles.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Prop(u8);

impl Prop {
    /// Numbers run from 1, and the last byte stands for a name written out.
    pub(crate) const COUNT: u8 = {
        assert!(NAMES.len() < u8::MAX as usize - 1);
        NAMES.len() as u8
    };

    pub const fn known(name: &str) -> Self {
        let name = name.as_bytes();
        let mut index = 0;
        while index < NAMES.len() {
            let known = NAMES[index].as_bytes();
            let mut at = 0;
            while at < known.len() && at < name.len() && known[at] == name[at] {
                at += 1;
            }
            if at == known.len() && at == name.len() {
                return Self(index as u8);
            }
            index += 1;
        }
        panic!("the name is not in props.json")
    }

    /// A property that no element of the app can have.
    pub const NEVER: Self = Self(u8::MAX);

    pub(crate) fn numbered(number: u8) -> Option<Self> {
        (1..=Self::COUNT).contains(&number).then(|| Self(number - 1))
    }

    /// Native code reads no other property.
    pub(crate) fn named(name: &str) -> Option<Self> {
        names().position(|known| known == name.as_bytes()).map(|index| Self(index as u8))
    }

    pub fn name(self) -> &'static str {
        names().nth(self.0.into()).and_then(|name| std::str::from_utf8(name).ok()).unwrap_or_default()
    }
}

fn names() -> impl Iterator<Item = &'static [u8]> {
    let mut rest = &TEXT[..];
    std::iter::from_fn(move || {
        let (&length, text) = rest.split_first()?;
        let (name, after) = text.split_at_checked(length.into())?;
        rest = after;
        Some(name)
    })
}

impl fmt::Display for Prop {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl fmt::Debug for Prop {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// The property of a name in `props.json`.
#[macro_export]
macro_rules! prop {
    ($name:literal) => {
        const { $crate::Prop::known($name) }
    };
}

/// An element has few properties, so lookups scan.
#[derive(Clone, Debug, Default)]
pub struct Props(Vec<(Prop, Value)>);

impl Props {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    #[inline(always)]
    pub fn get(&self, key: Prop) -> Option<&Value> {
        if key == Prop::NEVER { return None; }
        self.find(key)
    }

    fn find(&self, key: Prop) -> Option<&Value> {
        self.0.iter().find(|(name, _)| *name == key).map(|(_, value)| value)
    }

    /// Whether a boolean property is set, or `default` without one.
    #[inline(always)]
    pub fn flag(&self, key: Prop, default: bool) -> bool {
        if key == Prop::NEVER { return default; }
        self.find_flag(key, default)
    }

    fn find_flag(&self, key: Prop, default: bool) -> bool {
        self.find(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn contains_key(&self, key: Prop) -> bool {
        self.get(key).is_some()
    }

    pub fn insert(&mut self, key: Prop, value: Value) {
        match self.0.iter_mut().find(|(name, _)| *name == key) {
            Some((_, previous)) => *previous = value,
            None => self.0.push((key, value)),
        }
    }

    /// Append a property the caller knows is new.
    pub(crate) fn push(&mut self, key: Prop, value: Value) {
        self.0.push((key, value));
    }

    pub fn remove(&mut self, key: Prop) -> Option<Value> {
        let at = self.0.iter().position(|(name, _)| *name == key)?;
        Some(self.0.remove(at).1)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Value) -> bool) {
        self.0.retain(|(_, value)| keep(value));
    }

    pub fn iter(&self) -> impl Iterator<Item = (Prop, &Value)> {
        self.0.iter().map(|(key, value)| (*key, value))
    }
}

/// A missing property reads as null.
impl std::ops::Index<Prop> for Props {
    type Output = Value;

    fn index(&self, key: Prop) -> &Value {
        self.get(key).unwrap_or(&Value::Null)
    }
}

/// Equal properties, in any order.
impl PartialEq for Props {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(&other.0).all(|((key, value), (at, beside))| {
                if key == at { value == beside } else { other.get(*key) == Some(value) }
            })
    }
}

impl FromIterator<(Prop, Value)> for Props {
    fn from_iter<I: IntoIterator<Item = (Prop, Value)>>(entries: I) -> Self {
        let mut props = Self::new();
        for (key, value) in entries {
            props.insert(key, value);
        }
        props
    }
}

impl From<Map> for Props {
    fn from(map: Map) -> Self {
        Self(map.into_iter().filter_map(|(name, value)| Some((Prop::named(&name)?, value))).collect())
    }
}
