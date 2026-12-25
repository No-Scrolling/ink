//! The binary form of a value, described in `ink-runtime/program/README.md`.
use crate::{MAX_DEPTH, Map, Prop, Props, SmolStr, Value};

const END: u8 = 0;
const NULL: u8 = 1;
const FALSE: u8 = 2;
const TRUE: u8 = 3;
const UNSIGNED: u8 = 4;
const NEGATIVE: u8 = 5;
const FLOAT: u8 = 6;
const STRING: u8 = 7;
const ARRAY: u8 = 8;
const OBJECT: u8 = 9;

/// In place of a property's number, before a name that the program made as it ran.
const NAMED: u8 = 255;

/// Integers up to this size are exact, so they can travel as varints.
const EXACT: f64 = 9_007_199_254_740_992.0;

pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.push(NULL),
        Value::Bool(value) => out.push(if *value { TRUE } else { FALSE }),
        &Value::Number(value) => {
            if value.fract() == 0.0 && (0.0..=EXACT).contains(&value) {
                out.push(UNSIGNED);
                varint(value as u64, out);
            } else if value.fract() == 0.0 && (-EXACT..0.0).contains(&value) {
                out.push(NEGATIVE);
                varint((-value) as u64 - 1, out);
            } else if value.is_finite() {
                out.push(FLOAT);
                out.extend_from_slice(&value.to_le_bytes());
            } else {
                out.push(NULL);
            }
        }
        Value::String(value) => {
            out.push(STRING);
            varint(value.len() as u64, out);
            out.extend_from_slice(value.as_bytes());
        }
        Value::Array(values) => {
            out.push(ARRAY);
            for value in values {
                write(value, out);
            }
            out.push(END);
        }
        Value::Object(map) => {
            out.push(OBJECT);
            for (key, value) in map.iter() {
                // A key's length is one more than its bytes, so that zero ends the object.
                varint(key.len() as u64 + 1, out);
                out.extend_from_slice(key.as_bytes());
                write(value, out);
            }
            out.push(END);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Malformed,
    TooDeep,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Malformed => "malformed message",
            Self::TooDeep => "value is nested too deeply",
        })
    }
}

impl std::error::Error for DecodeError {}
ink_error::causes!(DecodeError);

pub fn decode(bytes: &[u8]) -> Result<Value, DecodeError> {
    let mut decoder = Decoder::new(bytes);
    let value = decoder.value()?;
    decoder.finish()?;
    Ok(value)
}

/// Reads values one at a time, for a reader that wants to know where each one lies.
pub struct Decoder<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0, depth: 0 }
    }

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn finish(&self) -> Result<(), DecodeError> {
        if self.at == self.bytes.len() { Ok(()) } else { Err(DecodeError::Malformed) }
    }

    #[inline]
    pub fn byte(&mut self) -> Result<u8, DecodeError> {
        let byte = *self.bytes.get(self.at).ok_or(DecodeError::Malformed)?;
        self.at += 1;
        Ok(byte)
    }

    fn take(&mut self, length: u64) -> Result<&'a [u8], DecodeError> {
        let rest = &self.bytes[self.at..];
        let length = usize::try_from(length).ok().filter(|&length| length <= rest.len()).ok_or(DecodeError::Malformed)?;
        self.at += length;
        Ok(&rest[..length])
    }

    /// A string without its tag.
    pub fn string(&mut self) -> Result<SmolStr, DecodeError> {
        let length = self.varint()?;
        self.text(length)
    }

    pub fn points(&mut self, pairs: u64) -> Result<Vec<[f32; 2]>, DecodeError> {
        let bytes = self.take(pairs.checked_mul(8).ok_or(DecodeError::Malformed)?)?;
        Ok(bytes.as_chunks::<4>().0.as_chunks::<2>().0.iter().map(|pair| pair.map(f32::from_le_bytes)).collect())
    }

    fn text(&mut self, length: u64) -> Result<SmolStr, DecodeError> {
        std::str::from_utf8(self.take(length)?).map(SmolStr::new).map_err(|_| DecodeError::Malformed)
    }

    pub fn varint(&mut self) -> Result<u64, DecodeError> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(DecodeError::Malformed)
    }

    /// Whether the next value is an array, which is then entered: read `item` until it is None.
    pub fn array(&mut self) -> Result<bool, DecodeError> {
        self.enter(ARRAY)
    }

    /// Whether the next value is an object, which is then entered: read `key` until it is None.
    pub fn object(&mut self) -> Result<bool, DecodeError> {
        self.enter(OBJECT)
    }

    #[inline]
    fn enter(&mut self, tag: u8) -> Result<bool, DecodeError> {
        if self.bytes.get(self.at) != Some(&tag) {
            return Ok(false);
        }
        if self.depth >= MAX_DEPTH {
            return Err(DecodeError::TooDeep);
        }
        self.depth += 1;
        self.at += 1;
        Ok(true)
    }

    /// Whether another item of the array follows.
    pub fn item(&mut self) -> Result<bool, DecodeError> {
        if *self.bytes.get(self.at).ok_or(DecodeError::Malformed)? != END {
            return Ok(true);
        }
        self.leave()?;
        Ok(false)
    }

    /// The next property's name, before its value.
    pub fn key(&mut self) -> Result<Option<SmolStr>, DecodeError> {
        match self.varint()? {
            0 => {
                self.depth = self.depth.checked_sub(1).ok_or(DecodeError::Malformed)?;
                Ok(None)
            }
            length => self.text(length - 1).map(Some),
        }
    }

    fn leave(&mut self) -> Result<(), DecodeError> {
        self.depth = self.depth.checked_sub(1).ok_or(DecodeError::Malformed)?;
        self.at += 1;
        Ok(())
    }

    /// An element's properties.
    pub fn props(&mut self) -> Result<Props, DecodeError> {
        let mut props = Props::new();
        self.depth += 1;
        loop {
            let prop = match self.byte()? {
                END => break,
                NAMED => Prop::named(&self.string()?),
                number => Some(Prop::numbered(number).ok_or(DecodeError::Malformed)?),
            };
            let value = self.value()?;
            if let Some(prop) = prop {
                props.push(prop, value);
            }
        }
        self.depth -= 1;
        Ok(props)
    }

    pub fn value(&mut self) -> Result<Value, DecodeError> {
        if self.array()? {
            let mut values = Vec::new();
            while self.item()? {
                values.push(self.value()?);
            }
            return Ok(Value::Array(values));
        }
        if self.object()? {
            let mut map = Map::new();
            while let Some(key) = self.key()? {
                map.push(key, self.value()?);
            }
            return Ok(Value::Object(map));
        }
        Ok(match self.byte()? {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            UNSIGNED => Value::Number(self.varint()? as f64),
            NEGATIVE => Value::Number(-(self.varint()? as f64) - 1.0),
            FLOAT => Value::Number(f64::from_le_bytes(self.take(8)?.try_into().map_err(|_| DecodeError::Malformed)?)),
            STRING => Value::String(self.string()?),
            _ => return Err(DecodeError::Malformed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_the_round_trip() {
        let value = Value::object([
            ("", Value::Null),
            ("flags", vec![true.into(), false.into()].into()),
            ("numbers", vec![0.into(), 127.into(), 128.into(), (-1).into(), 0.5.into(), 1e300.into(),
                9_007_199_254_740_993_u64.into()].into()),
            ("text", "é\0🙂".into()),
            ("long", "x".repeat(300).into()),
            ("nested", Value::object([("empty", Value::Array(vec![])), ("none", Value::object([]))])),
        ]);
        assert_eq!(decode(&encode(&value)), Ok(value));
    }

    #[test]
    fn small_integers_take_few_bytes() {
        assert_eq!(encode(&5.into()), [UNSIGNED, 5]);
        assert_eq!(encode(&300.into()), [UNSIGNED, 0xac, 2]);
        assert_eq!(encode(&(-1).into()), [NEGATIVE, 0]);
    }

    #[test]
    fn malformed_input_is_refused() {
        for bytes in [
            &[][..], &[END], &[10], &[0xff], &[UNSIGNED], &[UNSIGNED, 0x80], &[FLOAT, 0, 0],
            &[UNSIGNED, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 1],
            &[STRING, 2, b'a'], &[STRING, 1, 0xff], &[STRING, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1],
            &[ARRAY], &[ARRAY, NULL], &[OBJECT], &[OBJECT, 2], &[OBJECT, 2, b'a'], &[OBJECT, 2, b'a', END],
            &[NULL, NULL],
        ] {
            assert_eq!(decode(bytes), Err(DecodeError::Malformed), "{bytes:?}");
        }
        // Every truncation and every single changed byte either decodes or fails, without panicking.
        let whole = encode(&Value::object([("a", vec![1.into(), "bc".into(), 0.5.into()].into())]));
        for length in 0..whole.len() {
            assert!(decode(&whole[..length]).is_err());
        }
        for at in 0..whole.len() {
            for byte in 0..=u8::MAX {
                let mut changed = whole.clone();
                changed[at] = byte;
                let _ = decode(&changed);
            }
        }
    }

    #[test]
    fn deep_values_are_refused_without_overflowing() {
        let nested = |depth| [vec![ARRAY; depth], vec![END; depth]].concat();
        assert!(decode(&nested(MAX_DEPTH)).is_ok());
        assert_eq!(decode(&nested(MAX_DEPTH + 1)), Err(DecodeError::TooDeep));
        assert_eq!(decode(&vec![ARRAY; 1 << 20]), Err(DecodeError::TooDeep));
    }
}
