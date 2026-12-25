//! The basic URL parser of the WHATWG URL Standard, behind the `URL` class of `@ink/network`.
//! A URL crosses the boundary as its serialisation, which parses back to the same record,
//! so no state is held between calls.
//! <https://url.spec.whatwg.org/#concept-basic-url-parser>
//!
//! Adapted from whatwg-url 14.2.0, copyright (c) Sebastian Mayr, under the MIT licence:
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//! and associated documentation files (the "Software"), to deal in the Software without
//! restriction, including without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions: the above copyright notice
//! and this permission notice shall be included in all copies or substantial portions of the
//! Software. The Software is provided "as is", without warranty of any kind, express or implied,
//! including but not limited to the warranties of merchantability, fitness for a particular
//! purpose and noninfringement. In no event shall the authors or copyright holders be liable for
//! any claim, damages or other liability, arising from the Software or its use.
use std::fmt::Write;

/// What [`url`] does with its input. The others are setters, numbered as `url.ts` lists them.
pub(crate) const PARSE: u32 = 0;
const PROTOCOL: u32 = 1;
const USERNAME: u32 = 2;
const PASSWORD: u32 = 3;
const HOST: u32 = 4;
const HOSTNAME: u32 = 5;
const PORT: u32 = 6;
const PATHNAME: u32 = 7;
const SEARCH: u32 = 8;
const HASH: u32 = 9;

/// Parses `input` against `base`, or sets one component of the URL `base` to `input`.
/// Returns the serialisation, or nothing if the URL or its base is invalid.
pub(crate) fn url(operation: u32, input: &str, base: Option<&str>) -> Option<String> {
    let base = match base {
        Some(base) => Some(parse(base, None)?),
        None => None,
    };
    if operation == PARSE {
        return parse(input, base.as_ref()).map(|url| url.serialise());
    }
    let mut url = base?;
    url.set(operation, input);
    Some(url.serialise())
}

fn parse(input: &str, base: Option<&Url>) -> Option<Url> {
    let trimmed = input.trim_matches(|c| c <= ' ');
    let mut url = Url::default();
    Parser::new(trimmed, base, &mut url, None).run().then_some(url)
}

#[derive(Default)]
struct Url {
    scheme: String,
    username: String,
    password: String,
    /// Serialised, so that IP addresses are already in their canonical form.
    host: Option<String>,
    port: Option<u16>,
    /// Each segment follows a `/`. An opaque path is stored as it is.
    path: String,
    opaque: bool,
    query: Option<String>,
    fragment: Option<String>,
}

fn special(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "file" | "http" | "https" | "ws" | "wss")
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "ftp" => Some(21),
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Set {
    Control,
    Fragment,
    Query,
    SpecialQuery,
    Path,
    Userinfo,
}

fn encodes(set: Set, byte: u8) -> bool {
    if !(0x20..0x7f).contains(&byte) {
        return true;
    }
    let extra: &[u8] = match set {
        Set::Control => b"",
        Set::Fragment => b" \"<>`",
        Set::Query => b" \"#<>",
        Set::SpecialQuery => b" \"#<>'",
        Set::Path => b" \"#<>?`{}^",
        Set::Userinfo => b" \"#<>?`{}^/:;=@[\\]|",
    };
    extra.contains(&byte)
}

fn encode_char(output: &mut String, c: char, set: Set) {
    for &byte in c.encode_utf8(&mut [0; 4]).as_bytes() {
        if encodes(set, byte) {
            let digit = |value: u8| char::from(b"0123456789ABCDEF"[usize::from(value)]);
            output.push('%');
            output.push(digit(byte >> 4));
            output.push(digit(byte & 15));
        } else {
            output.push(char::from(byte));
        }
    }
}

fn encode(output: &mut String, text: &str, set: Set) {
    for c in text.chars() {
        encode_char(output, c, set);
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let digit = |at: usize| bytes.get(at).and_then(|&byte| char::from(byte).to_digit(16));
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (digit(index + 1), digit(index + 2))
        {
            output.push((high * 16 + low) as u8);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn forbidden_host(c: char) -> bool {
    matches!(c, '\0' | '\t' | '\n' | '\r' | ' ' | '#' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|')
}

fn host(input: &str, opaque: bool) -> Option<String> {
    if let Some(address) = input.strip_prefix('[') {
        return ipv6(address.strip_suffix(']')?);
    }
    if opaque {
        if input.contains(forbidden_host) {
            return None;
        }
        let mut output = String::new();
        encode(&mut output, input, Set::Control);
        return Some(output);
    }
    let domain = crate::idna::to_ascii(&percent_decode(input))?.into_owned();
    if domain.is_empty()
        || domain.contains(|c| forbidden_host(c) || c <= '\u{1f}' || c == '%' || c == '\u{7f}')
    {
        return None;
    }
    let mut parts = domain.strip_suffix('.').unwrap_or(&domain);
    if let Some(dot) = parts.rfind('.') {
        parts = &parts[dot + 1..];
    }
    let number = !parts.is_empty()
        && (parts.bytes().all(|byte| byte.is_ascii_digit()) || ipv4_number(parts).is_some());
    if number { ipv4(&domain) } else { Some(domain) }
}

/// Numbers too large for an address saturate, which fails the range checks.
fn ipv4_number(input: &str) -> Option<u64> {
    let (digits, radix) = match input.as_bytes() {
        [] => return None,
        [b'0', b'x' | b'X', ..] => (&input[2..], 16),
        [b'0', _, ..] => (&input[1..], 8),
        _ => (input, 10),
    };
    digits.chars().try_fold(0u64, |value, c| {
        Some(value.saturating_mul(radix.into()).saturating_add(c.to_digit(radix)?.into()))
    })
}

fn ipv4(input: &str) -> Option<String> {
    let input = input.strip_suffix('.').unwrap_or(input);
    let mut numbers = [0; 4];
    let mut count = 0;
    for part in input.split('.') {
        *numbers.get_mut(count)? = ipv4_number(part)?;
        count += 1;
    }
    let (&last, leading) = numbers[..count].split_last()?;
    if leading.iter().any(|&number| number > 255) || last >= 1u64 << (8 * (5 - count)) {
        return None;
    }
    let mut address = last as u32;
    for (index, &number) in leading.iter().enumerate() {
        address += (number as u32) << (8 * (3 - index));
    }
    Some(std::net::Ipv4Addr::from(address).to_string())
}

fn ipv6(input: &str) -> Option<String> {
    let input = input.as_bytes();
    let at = |index: usize| input.get(index).copied();
    let mut address = [0u16; 8];
    let mut piece = 0;
    let mut compress = None;
    let mut pointer = 0;
    if at(0) == Some(b':') {
        if at(1) != Some(b':') {
            return None;
        }
        pointer = 2;
        piece = 1;
        compress = Some(1);
    }
    while pointer < input.len() {
        if piece == 8 {
            return None;
        }
        if at(pointer) == Some(b':') {
            if compress.is_some() {
                return None;
            }
            pointer += 1;
            piece += 1;
            compress = Some(piece);
            continue;
        }
        let mut value = 0;
        let mut length = 0;
        while length < 4
            && let Some(digit) = at(pointer).and_then(|byte| char::from(byte).to_digit(16))
        {
            value = value * 16 + digit as u16;
            pointer += 1;
            length += 1;
        }
        match at(pointer) {
            Some(b'.') => {
                if length == 0 || piece > 6 {
                    return None;
                }
                pointer -= length;
                let mut seen = 0;
                while at(pointer).is_some() {
                    if seen > 0 {
                        if at(pointer) != Some(b'.') || seen == 4 {
                            return None;
                        }
                        pointer += 1;
                    }
                    let mut number = None;
                    while let Some(digit) = at(pointer).filter(u8::is_ascii_digit) {
                        let digit = u16::from(digit - b'0');
                        let next = match number {
                            None => digit,
                            Some(0) => return None,
                            Some(number) => number * 10 + digit,
                        };
                        if next > 255 {
                            return None;
                        }
                        number = Some(next);
                        pointer += 1;
                    }
                    let slot = address.get_mut(piece)?;
                    *slot = slot.wrapping_mul(256).wrapping_add(number?);
                    seen += 1;
                    if seen == 2 || seen == 4 {
                        piece += 1;
                    }
                }
                if seen != 4 {
                    return None;
                }
                break;
            }
            Some(b':') => {
                pointer += 1;
                at(pointer)?;
            }
            Some(_) => return None,
            None => {}
        }
        *address.get_mut(piece)? = value;
        piece += 1;
    }
    if let Some(compress) = compress {
        address[compress..].rotate_right(8 - piece);
    } else if piece != 8 {
        return None;
    }

    // The first longest run of at least two zeros is written as `::`.
    let mut longest = (8, 1);
    let mut start = 0;
    for (index, &value) in address.iter().enumerate() {
        if value != 0 {
            start = index + 1;
        } else if index + 1 - start > longest.1 {
            longest = (start, index + 1 - start);
        }
    }
    let mut output = String::from("[");
    let mut index = 0;
    while index < 8 {
        if index == longest.0 {
            output.push_str(if index == 0 { "::" } else { ":" });
            index += longest.1;
            continue;
        }
        let _ = write!(output, "{:x}", address[index]);
        if index != 7 {
            output.push(':');
        }
        index += 1;
    }
    output.push(']');
    Some(output)
}

fn drive_letter(text: &[u8]) -> bool {
    matches!(text, [letter, b':' | b'|'] if letter.is_ascii_alphabetic())
}

fn normalised_drive_letter(text: &[u8]) -> bool {
    matches!(text, [letter, b':'] if letter.is_ascii_alphabetic())
}

impl Url {
    fn credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    fn cannot_have_credentials(&self) -> bool {
        matches!(self.host.as_deref(), None | Some("")) || self.scheme == "file"
    }

    fn push_segment(&mut self, segment: &str) {
        self.path.push('/');
        self.path.push_str(segment);
    }

    fn shorten_path(&mut self) {
        if self.scheme == "file"
            && self.path.as_bytes().split_first().is_some_and(|(_, first)| normalised_drive_letter(first))
        {
            return;
        }
        if let Some(slash) = self.path.rfind('/') {
            self.path.truncate(slash);
        }
    }

    fn copy_authority(&mut self, base: &Url) {
        self.username.clone_from(&base.username);
        self.password.clone_from(&base.password);
        self.host.clone_from(&base.host);
        self.port = base.port;
    }

    fn serialise(&self) -> String {
        let mut output = String::with_capacity(self.scheme.len() + self.path.len() + 16);
        output.push_str(&self.scheme);
        output.push(':');
        if let Some(host) = &self.host {
            output.push_str("//");
            if self.credentials() {
                output.push_str(&self.username);
                if !self.password.is_empty() {
                    output.push(':');
                    output.push_str(&self.password);
                }
                output.push('@');
            }
            output.push_str(host);
            if let Some(port) = self.port {
                let _ = write!(output, ":{port}");
            }
        } else if !self.opaque && self.path.starts_with("//") {
            output.push_str("/.");
        }
        output.push_str(&self.path);
        for (mark, part) in [('?', &self.query), ('#', &self.fragment)] {
            if let Some(part) = part {
                output.push(mark);
                output.push_str(part);
            }
        }
        output
    }

    fn override_with(&mut self, input: &str, state: State) {
        Parser::new(input, None, self, Some(state)).run();
    }

    fn set(&mut self, operation: u32, value: &str) {
        match operation {
            PROTOCOL => {
                let mut input = String::from(value);
                input.push(':');
                self.override_with(&input, State::SchemeStart);
            }
            USERNAME | PASSWORD if !self.cannot_have_credentials() => {
                let mut encoded = String::new();
                encode(&mut encoded, value, Set::Userinfo);
                if operation == USERNAME {
                    self.username = encoded;
                } else {
                    self.password = encoded;
                }
            }
            HOST if !self.opaque => self.override_with(value, State::Host),
            HOSTNAME if !self.opaque => self.override_with(value, State::Hostname),
            PORT if !self.cannot_have_credentials() => {
                if value.is_empty() {
                    self.port = None;
                } else {
                    self.override_with(value, State::Port);
                }
            }
            PATHNAME if !self.opaque => {
                self.path.clear();
                self.override_with(value, State::PathStart);
            }
            SEARCH => {
                self.query = (!value.is_empty()).then(String::new);
                if self.query.is_some() {
                    self.override_with(value.strip_prefix('?').unwrap_or(value), State::Query);
                }
            }
            HASH => {
                self.fragment = (!value.is_empty()).then(String::new);
                if self.fragment.is_some() {
                    self.override_with(value.strip_prefix('#').unwrap_or(value), State::Fragment);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    SchemeStart,
    Scheme,
    NoScheme,
    SpecialRelativeOrAuthority,
    PathOrAuthority,
    Relative,
    RelativeSlash,
    SpecialAuthoritySlashes,
    SpecialAuthorityIgnoreSlashes,
    Authority,
    Host,
    Hostname,
    Port,
    File,
    FileSlash,
    FileHost,
    PathStart,
    Path,
    OpaquePath,
    Query,
    Fragment,
}

struct Parser<'a> {
    /// Without tabs and newlines.
    input: Vec<char>,
    base: Option<&'a Url>,
    url: &'a mut Url,
    stated: Option<State>,
}

impl<'a> Parser<'a> {
    fn new(input: &str, base: Option<&'a Url>, url: &'a mut Url, stated: Option<State>) -> Self {
        let input = input.chars().filter(|&c| !matches!(c, '\t' | '\n' | '\r')).collect();
        Self { input, base, url, stated }
    }

    /// False if the input is invalid. A setter keeps what was changed before the failure.
    fn run(self) -> bool {
        let mut state = self.stated.unwrap_or(State::SchemeStart);
        let mut buffer = String::new();
        let (mut at_seen, mut bracket, mut password_seen) = (false, false, false);
        // Signed, because a state can step back before the first code point to start again.
        let mut pointer: isize = 0;
        while pointer <= self.input.len() as isize {
            let c = self.input.get(pointer as usize).copied();
            let next = |offset: isize| self.input.get((pointer + offset) as usize).copied();
            let special = special(&self.url.scheme);
            let slash = c == Some('/') || (special && c == Some('\\'));
            let ends_authority = slash || matches!(c, None | Some('?' | '#'));
            match state {
                State::SchemeStart => match c {
                    Some(c) if c.is_ascii_alphabetic() => {
                        buffer.push(c.to_ascii_lowercase());
                        state = State::Scheme;
                    }
                    _ if self.stated.is_none() => {
                        state = State::NoScheme;
                        pointer -= 1;
                    }
                    _ => return false,
                },
                State::Scheme => match c {
                    Some(c) if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {
                        buffer.push(c.to_ascii_lowercase());
                    }
                    Some(':') => {
                        if self.stated.is_some() {
                            if special != self::special(&buffer)
                                || (buffer == "file" && (self.url.credentials() || self.url.port.is_some()))
                                || (self.url.scheme == "file" && self.url.host.as_deref() == Some(""))
                            {
                                return true;
                            }
                            self.url.scheme = buffer;
                            if self.url.port == default_port(&self.url.scheme) {
                                self.url.port = None;
                            }
                            return true;
                        }
                        self.url.scheme = std::mem::take(&mut buffer);
                        let special = self::special(&self.url.scheme);
                        if self.url.scheme == "file" {
                            state = State::File;
                        } else if special && self.base.is_some_and(|base| base.scheme == self.url.scheme) {
                            state = State::SpecialRelativeOrAuthority;
                        } else if special {
                            state = State::SpecialAuthoritySlashes;
                        } else if next(1) == Some('/') {
                            state = State::PathOrAuthority;
                            pointer += 1;
                        } else {
                            self.url.opaque = true;
                            state = State::OpaquePath;
                        }
                    }
                    _ if self.stated.is_none() => {
                        buffer.clear();
                        state = State::NoScheme;
                        pointer = -1;
                    }
                    _ => return false,
                },
                State::NoScheme => {
                    let Some(base) = self.base else { return false };
                    if base.opaque {
                        if c != Some('#') {
                            return false;
                        }
                        self.url.scheme.clone_from(&base.scheme);
                        self.url.path.clone_from(&base.path);
                        self.url.opaque = true;
                        self.url.query.clone_from(&base.query);
                        self.url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else {
                        state = if base.scheme == "file" { State::File } else { State::Relative };
                        pointer -= 1;
                    }
                }
                State::SpecialRelativeOrAuthority => {
                    if c == Some('/') && next(1) == Some('/') {
                        state = State::SpecialAuthorityIgnoreSlashes;
                        pointer += 1;
                    } else {
                        state = State::Relative;
                        pointer -= 1;
                    }
                }
                State::PathOrAuthority => {
                    if c == Some('/') {
                        state = State::Authority;
                    } else {
                        state = State::Path;
                        pointer -= 1;
                    }
                }
                State::Relative => {
                    let Some(base) = self.base else { return false };
                    self.url.scheme.clone_from(&base.scheme);
                    if c == Some('/') || (self::special(&self.url.scheme) && c == Some('\\')) {
                        state = State::RelativeSlash;
                    } else {
                        self.url.copy_authority(base);
                        self.url.path.clone_from(&base.path);
                        self.url.query.clone_from(&base.query);
                        match c {
                            Some('?') => {
                                self.url.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.url.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.url.query = None;
                                // Unlike shortening, this removes a lone drive letter too.
                                if let Some(slash) = self.url.path.rfind('/') {
                                    self.url.path.truncate(slash);
                                }
                                state = State::Path;
                                pointer -= 1;
                            }
                            None => {}
                        }
                    }
                }
                State::RelativeSlash => {
                    if special && matches!(c, Some('/' | '\\')) {
                        state = State::SpecialAuthorityIgnoreSlashes;
                    } else if c == Some('/') {
                        state = State::Authority;
                    } else {
                        let Some(base) = self.base else { return false };
                        self.url.copy_authority(base);
                        state = State::Path;
                        pointer -= 1;
                    }
                }
                State::SpecialAuthoritySlashes => {
                    state = State::SpecialAuthorityIgnoreSlashes;
                    if c == Some('/') && next(1) == Some('/') {
                        pointer += 1;
                    } else {
                        pointer -= 1;
                    }
                }
                State::SpecialAuthorityIgnoreSlashes => {
                    if !matches!(c, Some('/' | '\\')) {
                        state = State::Authority;
                        pointer -= 1;
                    }
                }
                State::Authority => match c {
                    Some('@') => {
                        if at_seen {
                            buffer.insert_str(0, "%40");
                        }
                        at_seen = true;
                        for c in buffer.chars() {
                            if c == ':' && !password_seen {
                                password_seen = true;
                                continue;
                            }
                            let part = if password_seen { &mut self.url.password } else { &mut self.url.username };
                            encode_char(part, c, Set::Userinfo);
                        }
                        buffer.clear();
                    }
                    _ if ends_authority => {
                        if at_seen && buffer.is_empty() {
                            return false;
                        }
                        pointer -= buffer.chars().count() as isize + 1;
                        buffer.clear();
                        state = State::Host;
                    }
                    Some(c) => buffer.push(c),
                    None => {}
                },
                State::Host | State::Hostname => {
                    if self.stated.is_some() && self.url.scheme == "file" {
                        pointer -= 1;
                        state = State::FileHost;
                    } else if c == Some(':') && !bracket {
                        if buffer.is_empty() {
                            return false;
                        }
                        if self.stated == Some(State::Hostname) {
                            return true;
                        }
                        let Some(host) = host(&buffer, !special) else { return false };
                        self.url.host = Some(host);
                        buffer.clear();
                        state = State::Port;
                    } else if ends_authority {
                        pointer -= 1;
                        if special && buffer.is_empty() {
                            return false;
                        }
                        if self.stated.is_some()
                            && buffer.is_empty()
                            && (self.url.credentials() || self.url.port.is_some())
                        {
                            return true;
                        }
                        let Some(host) = host(&buffer, !special) else { return false };
                        self.url.host = Some(host);
                        buffer.clear();
                        state = State::PathStart;
                        if self.stated.is_some() {
                            return true;
                        }
                    } else if let Some(c) = c {
                        bracket = c == '[' || (bracket && c != ']');
                        buffer.push(c);
                    }
                }
                State::Port => match c {
                    Some(c) if c.is_ascii_digit() => buffer.push(c),
                    _ if ends_authority || self.stated.is_some() => {
                        if !buffer.is_empty() {
                            let Ok(port) = buffer.parse::<u16>() else { return false };
                            self.url.port = Some(port).filter(|&port| Some(port) != default_port(&self.url.scheme));
                            buffer.clear();
                        }
                        if self.stated.is_some() {
                            return true;
                        }
                        state = State::PathStart;
                        pointer -= 1;
                    }
                    _ => return false,
                },
                State::File => {
                    self.url.scheme = "file".into();
                    self.url.host = Some(String::new());
                    if matches!(c, Some('/' | '\\')) {
                        state = State::FileSlash;
                    } else if let Some(base) = self.base.filter(|base| base.scheme == "file") {
                        self.url.host.clone_from(&base.host);
                        self.url.path.clone_from(&base.path);
                        self.url.query.clone_from(&base.query);
                        match c {
                            Some('?') => {
                                self.url.query = Some(String::new());
                                state = State::Query;
                            }
                            Some('#') => {
                                self.url.fragment = Some(String::new());
                                state = State::Fragment;
                            }
                            Some(_) => {
                                self.url.query = None;
                                if self.starts_with_drive_letter(pointer) {
                                    self.url.path.clear();
                                } else {
                                    self.url.shorten_path();
                                }
                                state = State::Path;
                                pointer -= 1;
                            }
                            None => {}
                        }
                    } else {
                        state = State::Path;
                        pointer -= 1;
                    }
                }
                State::FileSlash => {
                    if matches!(c, Some('/' | '\\')) {
                        state = State::FileHost;
                    } else {
                        if let Some(base) = self.base.filter(|base| base.scheme == "file") {
                            let first = base.path.split('/').nth(1).unwrap_or_default();
                            if !self.starts_with_drive_letter(pointer) && normalised_drive_letter(first.as_bytes()) {
                                self.url.push_segment(first);
                            }
                            self.url.host.clone_from(&base.host);
                        }
                        state = State::Path;
                        pointer -= 1;
                    }
                }
                State::FileHost => {
                    if matches!(c, None | Some('/' | '\\' | '?' | '#')) {
                        pointer -= 1;
                        if self.stated.is_none() && drive_letter(buffer.as_bytes()) {
                            // The buffer becomes the first segment of the path.
                            state = State::Path;
                        } else {
                            let mut name = String::new();
                            if !buffer.is_empty() {
                                let Some(parsed) = host(&buffer, !special) else { return false };
                                name = parsed;
                            }
                            if name == "localhost" {
                                name.clear();
                            }
                            self.url.host = Some(name);
                            if self.stated.is_some() {
                                return true;
                            }
                            buffer.clear();
                            state = State::PathStart;
                        }
                    } else if let Some(c) = c {
                        buffer.push(c);
                    }
                }
                State::PathStart => {
                    if special {
                        state = State::Path;
                        if !matches!(c, Some('/' | '\\')) {
                            pointer -= 1;
                        }
                    } else if self.stated.is_none() && c == Some('?') {
                        self.url.query = Some(String::new());
                        state = State::Query;
                    } else if self.stated.is_none() && c == Some('#') {
                        self.url.fragment = Some(String::new());
                        state = State::Fragment;
                    } else if c.is_some() {
                        state = State::Path;
                        if c != Some('/') {
                            pointer -= 1;
                        }
                    } else if self.stated.is_some() && self.url.host.is_none() {
                        self.url.push_segment("");
                    }
                }
                State::Path => {
                    let ends = slash || c.is_none() || (self.stated.is_none() && matches!(c, Some('?' | '#')));
                    if ends {
                        let dots = |segment: &str| match segment.len() {
                            1 => u8::from(segment == "."),
                            2 => u8::from(segment == "..") * 2,
                            3 => u8::from(segment.eq_ignore_ascii_case("%2e")),
                            4 => u8::from(segment.eq_ignore_ascii_case(".%2e") || segment.eq_ignore_ascii_case("%2e.")) * 2,
                            6 => u8::from(segment.eq_ignore_ascii_case("%2e%2e")) * 2,
                            _ => 0,
                        };
                        match dots(&buffer) {
                            2 => {
                                self.url.shorten_path();
                                if !slash {
                                    self.url.push_segment("");
                                }
                            }
                            1 => {
                                if !slash {
                                    self.url.push_segment("");
                                }
                            }
                            _ => {
                                if self.url.scheme == "file"
                                    && self.url.path.is_empty()
                                    && drive_letter(buffer.as_bytes())
                                {
                                    buffer.replace_range(1.., ":");
                                }
                                self.url.push_segment(&buffer);
                            }
                        }
                        buffer.clear();
                        if c == Some('?') {
                            self.url.query = Some(String::new());
                            state = State::Query;
                        }
                        if c == Some('#') {
                            self.url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                    } else if let Some(c) = c {
                        encode_char(&mut buffer, c, Set::Path);
                    }
                }
                State::OpaquePath => match c {
                    Some('?') => {
                        self.url.query = Some(String::new());
                        state = State::Query;
                    }
                    Some('#') => {
                        self.url.fragment = Some(String::new());
                        state = State::Fragment;
                    }
                    Some(' ') if matches!(next(1), Some('?' | '#')) => self.url.path.push_str("%20"),
                    Some(c) => encode_char(&mut self.url.path, c, Set::Control),
                    None => {}
                },
                State::Query => {
                    if c.is_none() || (self.stated.is_none() && c == Some('#')) {
                        let set = if special { Set::SpecialQuery } else { Set::Query };
                        encode(self.url.query.get_or_insert_default(), &buffer, set);
                        buffer.clear();
                        if c.is_some() {
                            self.url.fragment = Some(String::new());
                            state = State::Fragment;
                        }
                    } else if let Some(c) = c {
                        buffer.push(c);
                    }
                }
                State::Fragment => {
                    if let Some(c) = c {
                        encode_char(self.url.fragment.get_or_insert_default(), c, Set::Fragment);
                    }
                }
            }
            pointer += 1;
        }
        true
    }

    fn starts_with_drive_letter(&self, pointer: isize) -> bool {
        match &self.input[pointer as usize..] {
            [letter, ':' | '|', rest @ ..] => {
                letter.is_ascii_alphabetic() && matches!(rest.first(), None | Some('/' | '\\' | '?' | '#'))
            }
            _ => false,
        }
    }
}
