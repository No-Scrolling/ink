//! What there is without ICU: English, in one form for each kind of value, whatever an app asks for.
use std::{ffi::c_long, path::Path};

/// The kind of each part of some text, as patterns and the operations name them.
type Parts = Vec<(char, String)>;

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const UNITS: [&str; 8] = ["year", "quarter", "month", "week", "day", "hour", "minute", "second"];

/// The C library's `struct tm`.
#[repr(C)]
#[derive(Default)]
struct Clock {
    second: i32,
    minute: i32,
    hour: i32,
    date: i32,
    month: i32,
    year: i32,
    weekday: i32,
    day: i32,
    summer: i32,
    offset: c_long,
    zone: usize,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, clock: *mut Clock) -> *mut Clock;
    fn gmtime_r(time: *const i64, clock: *mut Clock) -> *mut Clock;
}

fn canonical(tag: &str) -> String {
    let mut first = true;
    let mut extension = false;
    let words = tag.split('-').map(|word| {
        extension |= word.len() == 1;
        let lower = word.to_ascii_lowercase();
        if std::mem::take(&mut first) || extension {
            return lower;
        }
        match word.len() {
            2 => lower.to_ascii_uppercase(),
            4 if !word.as_bytes()[0].is_ascii_digit() => format!("{}{}", lower[..1].to_ascii_uppercase(), &lower[1..]),
            _ => lower,
        }
    });
    words.collect::<Vec<_>>().join("-")
}

fn zone(name: &str) -> Option<String> {
    if name.eq_ignore_ascii_case("UTC") {
        return Some("UTC".into());
    }
    let is_name = name.split('/').all(|part| part.starts_with(|c: char| c.is_ascii_alphabetic()));
    (is_name && Path::new("/usr/share/zoneinfo").join(name).is_file()).then(|| name.to_owned())
}

fn pattern(wanted: &str) -> String {
    let (day, clock) = if let [date @ (b'-' | b'0'..=b'9'), time] = wanted.as_bytes() {
        (if *date == b'-' { "" } else { "MM/dd/yyyy" }.to_owned(), if *time == b'-' { "" } else { "hh:mm:ss a" }.to_owned())
    } else {
        let has = |letters: &str| wanted.contains(|c| letters.contains(c));
        let join = |fields: &[(&str, &str)], by: &str| {
            fields.iter().filter(|(letters, _)| has(letters)).map(|(_, field)| *field).collect::<Vec<_>>().join(by)
        };
        let mut clock = join(&[("jhHkK", if has("Hk") { "HH" } else { "hh" }), ("m", "mm"), ("s", "ss")], ":");
        if has("jhK") {
            clock += " a";
        }
        let day = join(&[("M", "MM"), ("d", "dd"), ("y", "yyyy")], "/");
        (join(&[("E", if has("E") && wanted.contains("EEEE") { "EEEE" } else { "EEE" })], "") + if has("E") && !day.is_empty() { ", " } else { "" } + &day, clock)
    };
    let between = if day.is_empty() || clock.is_empty() { "" } else { ", " };
    day + between + &clock
}

fn date(zone: &str, pattern: &str, time: f64) -> Parts {
    let seconds = (time / 1000.0).floor() as i64;
    let mut clock = Clock::default();
    unsafe {
        if matches!(zone, "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT") { gmtime_r(&seconds, &mut clock) } else { localtime_r(&seconds, &mut clock) };
    }
    let mut parts = Parts::new();
    for run in pattern.chars().collect::<Vec<_>>().chunk_by(|a, b| a == b) {
        let (letter, width) = (run[0], run.len());
        let number = |value: i32| format!("{value:0width$}");
        let text = match letter {
            'y' => format!("{:0width$}", clock.year + 1900, width = if clock.year < -1900 { 5 } else { 4 }),
            'M' => number(clock.month + 1),
            'd' => number(clock.date),
            'E' => DAYS[clock.weekday as usize][..if width == 4 { DAYS[clock.weekday as usize].len() } else { 3 }].to_owned(),
            'H' => number(clock.hour),
            'k' => number((clock.hour + 23) % 24 + 1),
            'K' => number(clock.hour % 12),
            'h' => number((clock.hour + 11) % 12 + 1),
            'm' => number(clock.minute),
            's' => number(clock.second),
            'a' => if clock.hour < 12 { "AM" } else { "PM" }.to_owned(),
            other => {
                parts.push(('l', other.to_string().repeat(width)));
                continue;
            }
        };
        parts.push((letter, text));
    }
    parts
}

fn number(value: &str) -> Parts {
    if value.ends_with(|c: char| !c.is_ascii_digit()) || value.contains(['e', 'E']) {
        return vec![('i', value.to_owned())];
    }
    let mut parts = Parts::new();
    let digits = value.strip_prefix('-').inspect(|_| parts.push(('s', "-".into()))).unwrap_or(value);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    parts.push(('i', whole.to_owned()));
    if !fraction.is_empty() {
        parts.push(('d', ".".into()));
        parts.push(('f', fraction.to_owned()));
    }
    parts
}

fn relative(value: &str) -> Option<Parts> {
    let (unit, offset) = value.split_once(' ')?;
    let unit = UNITS.get(unit.parse::<usize>().ok()?)?;
    let (past, amount) = offset.strip_prefix('-').map_or((false, offset), |amount| (true, amount));
    let ending = if amount == "1" { "" } else { "s" };
    let mut parts = number(amount);
    if !past {
        parts.insert(0, ('l', "in ".into()));
    }
    parts.push(('l', format!(" {unit}{ending}{}", if past { " ago" } else { "" })));
    Some(parts)
}

fn plural(kind: &str, value: &str) -> &'static str {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if kind != "ordinal" {
        return if digits == "1" { "one" } else { "other" };
    }
    match digits.parse::<f64>().map(|number| (number % 10.0, number % 100.0)) {
        Ok((1.0, rest)) if rest != 11.0 => "one",
        Ok((2.0, rest)) if rest != 12.0 => "two",
        Ok((3.0, rest)) if rest != 13.0 => "few",
        _ => "other",
    }
}

/// `sources` says that each part begins with the end of a range that it is from.
fn write(parts: Parts, with_parts: bool, sources: &[char]) -> String {
    let text: String = parts.iter().map(|(_, text)| text.as_str()).collect();
    if !with_parts {
        return text;
    }
    let mut runs = String::new();
    for (index, (letter, text)) in parts.iter().enumerate() {
        runs.extend(sources.get(index));
        runs += &format!("{letter}{}", text.len());
    }
    runs + "\n" + &text
}

pub(crate) fn intl(operation: u32, request: &str, value: &str) -> Option<String> {
    // The first two lines of a formatter are for a device whose settings can change.
    let line = |index: usize| request.split('\n').nth(index + 2).unwrap_or_default();
    match operation {
        0 => Some(super::defaults()),
        1 => Some(canonical(request)),
        2 => matches!(request, "en" | "en-US").then(|| request.to_owned()),
        3 => matches!(value, "" | "latn").then(|| "latn".into()),
        4 => Some("gregory".into()),
        5 => zone(request),
        6 => Some(pattern(value)),
        7 => Some("2".into()),
        8 => Some(if value == "ordinal" { "one two few other" } else { "one other" }.into()),
        10 | 11 => Some(write(date(line(1), line(2), value.parse().ok()?), operation == 11, &[])),
        12 => {
            let (start, end) = value.split_once(' ')?;
            let pattern = pattern(line(2));
            let [start, end] = [start, end].map(|time| time.parse().map(|time| date(line(1), &pattern, time)));
            let (mut parts, end) = (start.ok()?, end.ok()?);
            if parts == end {
                return None;
            }
            let sources = [vec!['<'; parts.len()], vec!['='], vec!['>'; end.len()]].concat();
            parts.push(('l', " - ".into()));
            parts.extend(end);
            Some(write(parts, true, &sources))
        }
        13 | 14 => Some(write(number(value), operation == 14, &[])),
        15 | 16 => Some(write(relative(value)?, operation == 16, &[])),
        17 => Some(plural(line(1), value).into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::intl;

    /// 13:05:09 UTC on 1 May 2026.
    const MAY: &str = "1777640709000";

    #[test]
    fn dates_and_times_are_american_english() {
        let date = |pattern: &str, time: &str| intl(10, &format!("\n\nde\nUTC\n{pattern}"), time).unwrap();
        let pattern = |wanted: &str| intl(6, "de", wanted).unwrap();
        assert_eq!(date(&pattern("33"), MAY), "05/01/2026, 01:05:09 PM");
        assert_eq!(date(&pattern("yMd"), MAY), "05/01/2026");
        assert_eq!(date(&pattern("jms"), "0"), "12:00:00 AM");
        assert_eq!(date(&pattern("Hm"), MAY), "13:05");
        assert_eq!(date(&pattern("EEEEd"), MAY), "Friday, 01");
        assert_eq!(date(&pattern("yMd"), "-1"), "12/31/1969");
        assert_eq!(intl(11, "\n\nde\nUTC\ndd/MM", MAY).unwrap(), "d2l1M2\n01/05");
        assert_eq!(intl(12, "\n\nde\nUTC\nyMd", &format!("{MAY} {MAY}")), None);
        assert_eq!(intl(12, "\n\nde\nUTC\nd", &format!("{MAY} 1777727109000")).unwrap(), "<d2=l3>d2\n01 - 02");
    }

    #[test]
    fn numbers_keep_the_digits_they_are_given() {
        let number = |operation, value: &str| intl(operation, "\n\nde\n.###", value).unwrap();
        for value in ["1234567.891", "-0", "NaN", "-Infinity", "12345678901234567891", "1e+21"] {
            assert_eq!(number(13, value), value);
        }
        assert_eq!(number(14, "-12.5"), "s1i2d1f1\n-12.5");
    }

    #[test]
    fn relative_times_and_plurals_are_english() {
        let relative = |value: &str| intl(15, "\n\nde\n0\nauto", value).unwrap();
        assert_eq!([relative("4 -1"), relative("3 2"), relative("7 0")], ["1 day ago", "in 2 weeks", "in 0 seconds"]);
        let ordinal = |value: &str| intl(17, "\n\nde\nordinal\n.###", value).unwrap();
        assert_eq!(["1", "2", "3", "11", "23"].map(ordinal), ["one", "two", "few", "other", "few"]);
    }

    #[test]
    fn names_have_one_spelling() {
        assert_eq!(intl(1, "EN-latn-gb-U-NU-LATN", "").unwrap(), "en-Latn-GB-u-nu-latn");
        assert_eq!(intl(5, "utc", "").unwrap(), "UTC");
        assert_eq!(intl(5, "../etc/passwd", ""), None);
        assert_eq!(intl(5, "Nowhere/Here", ""), None);
    }
}
