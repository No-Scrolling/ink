//! JSON text, for what Kotlin and browsers exchange. Releases without native calls never meet
//! a number that is not an integer, so they leave Rust's conversions for those out.
use crate::{DecodeError, MAX_DEPTH, Map, Value};

pub fn parse(text: &str) -> Result<Value, DecodeError> {
    let mut parser = Parser { text, at: 0 };
    let value = parser.value(0)?;
    parser.space();
    if parser.at == text.len() { Ok(value) } else { Err(DecodeError::Malformed) }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.space();
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, byte: u8) -> Result<(), DecodeError> {
        if self.eat(byte) { Ok(()) } else { Err(DecodeError::Malformed) }
    }

    fn value(&mut self, depth: usize) -> Result<Value, DecodeError> {
        self.space();
        match self.peek() {
            Some(b'[' | b'{') if depth >= MAX_DEPTH => Err(DecodeError::TooDeep),
            Some(b'[') => {
                self.at += 1;
                let mut values = Vec::new();
                if !self.eat(b']') {
                    loop {
                        values.push(self.value(depth + 1)?);
                        if self.eat(b']') {
                            break;
                        }
                        self.expect(b',')?;
                    }
                }
                Ok(Value::Array(values))
            }
            Some(b'{') => {
                self.at += 1;
                let mut map = Map::new();
                if !self.eat(b'}') {
                    loop {
                        self.space();
                        let key = self.string()?;
                        self.expect(b':')?;
                        map.insert(key, self.value(depth + 1)?);
                        if self.eat(b'}') {
                            break;
                        }
                        self.expect(b',')?;
                    }
                }
                Ok(Value::Object(map))
            }
            Some(b'"') => Ok(Value::String(self.string()?.into())),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => {
                for (word, value) in [("null", Value::Null), ("true", Value::Bool(true)), ("false", Value::Bool(false))] {
                    if self.text[self.at..].starts_with(word) {
                        self.at += word.len();
                        return Ok(value);
                    }
                }
                Err(DecodeError::Malformed)
            }
        }
    }

    fn digits(&mut self) -> Result<usize, DecodeError> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        if self.at == start { Err(DecodeError::Malformed) } else { Ok(self.at - start) }
    }

    fn number(&mut self) -> Result<Value, DecodeError> {
        let start = self.at;
        let negative = self.peek() == Some(b'-');
        self.at += usize::from(negative);
        let leading_zero = self.peek() == Some(b'0');
        let length = self.digits()?;
        if leading_zero && length > 1 {
            return Err(DecodeError::Malformed);
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        let text = &self.text[start..self.at];
        // Eighteen digits fit an i64, and converting one rounds as parsing its text would.
        if integer && length <= 18 {
            let value = text.bytes().skip(usize::from(negative)).fold(0_i64, |value, digit| value * 10 + i64::from(digit - b'0'));
            return Ok(Value::Number(if negative { -(value as f64) } else { value as f64 }));
        }
        #[cfg(feature = "json-numbers")]
        {
            float(text).map(Value::Number).ok_or(DecodeError::Malformed)
        }
        #[cfg(not(feature = "json-numbers"))]
        Err(DecodeError::Malformed)
    }

    fn string(&mut self) -> Result<String, DecodeError> {
        if self.peek() != Some(b'"') {
            return Err(DecodeError::Malformed);
        }
        self.at += 1;
        let mut value = String::new();
        loop {
            let rest = &self.text[self.at..];
            let plain = plain(rest.as_bytes());
            value.push_str(&rest[..plain]);
            self.at += plain + 1;
            match rest.as_bytes().get(plain) {
                Some(b'"') => return Ok(value),
                Some(b'\\') => value.push(self.escape()?),
                _ => return Err(DecodeError::Malformed),
            }
        }
    }

    fn escape(&mut self) -> Result<char, DecodeError> {
        let byte = self.peek().ok_or(DecodeError::Malformed)?;
        self.at += 1;
        Ok(match byte {
            b'"' | b'\\' | b'/' => byte as char,
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.unit()?;
                if (0xd800..0xdc00).contains(&first) && self.text[self.at..].starts_with("\\u") {
                    let rewind = self.at;
                    self.at += 2;
                    let second = self.unit()?;
                    if (0xdc00..0xe000).contains(&second) {
                        let scalar = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
                        return char::from_u32(scalar).ok_or(DecodeError::Malformed);
                    }
                    self.at = rewind;
                }
                // Text here is UTF-8, which has no lone surrogates.
                char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            _ => return Err(DecodeError::Malformed),
        })
    }

    fn unit(&mut self) -> Result<u32, DecodeError> {
        let mut unit = 0;
        for _ in 0..4 {
            let digit = self.peek().and_then(|byte| (byte as char).to_digit(16)).ok_or(DecodeError::Malformed)?;
            unit = unit * 16 + digit;
            self.at += 1;
        }
        Ok(unit)
    }
}

/// The double nearest to a number's text.
#[cfg(all(feature = "json-numbers", not(target_os = "android")))]
fn float(text: &str) -> Option<f64> {
    text.parse().ok()
}

/// Android's C library rounds as Rust does, and spares releases Rust's 10 KB table of powers.
#[cfg(all(feature = "json-numbers", target_os = "android"))]
fn float(text: &str) -> Option<f64> {
    unsafe extern "C" {
        fn strtod(text: *const std::ffi::c_char, end: *mut *mut std::ffi::c_char) -> f64;
    }
    let terminated = std::ffi::CString::new(text).ok()?;
    // SAFETY: the text ends in a NUL, and no end is asked for.
    Some(unsafe { strtod(terminated.as_ptr(), std::ptr::null_mut()) })
}

pub fn write(value: &Value) -> String {
    let mut out = String::new();
    push(value, &mut out);
    out
}

fn push(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        &Value::Number(value) => number(value, out),
        Value::String(value) => string(value, out),
        Value::Array(values) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                push(value, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, value)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                string(key, out);
                out.push(':');
                push(value, out);
            }
            out.push('}');
        }
    }
}

/// As JavaScript writes it.
fn number(value: f64, out: &mut String) {
    use std::fmt::Write;
    if value.fract() == 0.0 && value.abs() < 1e18 {
        let _ = write!(out, "{}", value as i64);
        return;
    }
    #[cfg(feature = "json-numbers")]
    if value.is_finite() {
        if value.abs() >= 1e21 || value.abs() < 1e-6 {
            let text = format!("{value:e}");
            match text.split_once('e') {
                Some((digits, exponent)) if !exponent.starts_with('-') => {
                    let _ = write!(out, "{digits}e+{exponent}");
                }
                _ => out.push_str(&text),
            }
        } else {
            let _ = write!(out, "{value}");
        }
        return;
    }
    out.push_str("null");
}

/// How many bytes come before the first that a JSON string escapes. Texts are long, so this takes eight at a time.
fn plain(text: &[u8]) -> usize {
    const ONES: u64 = u64::MAX / 0xff;
    let (words, rest) = text.as_chunks::<8>();
    for (index, word) in words.iter().enumerate() {
        let word = u64::from_le_bytes(*word);
        // The top bit of each byte that is below a limit. Past the first, a borrow can set others.
        let below = |word: u64, limit: u64| word.wrapping_sub(ONES * limit) & !word & (ONES << 7);
        let found = below(word, 0x20) | below(word ^ (ONES * u64::from(b'"')), 1) | below(word ^ (ONES * u64::from(b'\\')), 1);
        if found != 0 {
            return index * 8 + found.trailing_zeros() as usize / 8;
        }
    }
    let escaped = rest.iter().position(|&byte| byte == b'"' || byte == b'\\' || byte < 0x20);
    text.len() - rest.len() + escaped.unwrap_or(rest.len())
}

fn string(value: &str, out: &mut String) {
    out.push('"');
    let mut rest = value;
    loop {
        let (text, after) = rest.split_at(plain(rest.as_bytes()));
        out.push_str(text);
        let Some(&byte) = after.as_bytes().first() else { break };
        rest = &after[1..];
        out.push_str(match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x8 => "\\b",
            0x9 => "\\t",
            0xa => "\\n",
            0xc => "\\f",
            0xd => "\\r",
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(HEX[usize::from(byte >> 4)] as char);
                out.push(HEX[usize::from(byte & 15)] as char);
                continue;
            }
        });
    }
    out.push('"');
}

#[cfg(all(test, feature = "json-numbers"))]
mod tests {
    use super::*;

    /// Text as Node writes it, so these are not this module's own opinion.
    const CANONICAL: &str = r#"{"a":[null,true,false,0,-1,1.5,1e+21,1e-7,0.000001,123456789012345680000],"é\u0001\b\t\n\f\r\"\\/":"🙂","":{}}"#;

    #[test]
    fn text_from_javascript_reads_and_writes_back() {
        assert_eq!(write(&parse(CANONICAL).unwrap()), CANONICAL);
        assert_eq!(parse(r#" [ "\ud83d\ude00\/\u0041" , -0.5e+1 ] "#), Ok(vec!["😀/A".into(), (-5).into()].into()));
        assert_eq!(parse(r#""a\ud800b\udc00\ud800\u0041""#), Ok("a\u{fffd}b\u{fffd}\u{fffd}A".into()));
    }

    #[test]
    fn strings_escape_the_same_at_every_place() {
        for (text, written) in [("\"", r#"\""#), ("\\", r"\\"), ("\u{1f}", r"\u001f"), ("\u{7f}é\"", "\u{7f}é\\\""), ("🙂", "🙂")] {
            for before in 0..18 {
                let around = |text: &str| format!("{}{text} and more", "x".repeat(before));
                let json = format!("\"{}\"", around(written));
                assert_eq!(write(&around(text).into()), json);
                assert_eq!(parse(&json), Ok(around(text).into()));
            }
        }
    }

    #[test]
    fn malformed_text_is_refused() {
        for text in ["", "[", "[1,]", "{\"a\"}", "{\"a\":1,}", "{a:1}", "01", "1.", "-", "+1", "NaN", "tru",
            "\"", "\"\\", "\"\\x\"", "\"\\u12\"", "\"\u{1}\"", "1 2", "'a'"] {
            assert_eq!(parse(text), Err(DecodeError::Malformed), "{text:?}");
        }
        assert_eq!(parse(&"[".repeat(1 << 20)), Err(DecodeError::TooDeep));
    }
}
