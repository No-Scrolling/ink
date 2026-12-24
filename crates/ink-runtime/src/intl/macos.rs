use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_void},
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
};

use super::with_parts;

type Status = i32;
type Handle = *mut c_void;

#[link(name = "icucore")]
unsafe extern "C" {
    fn uloc_forLanguageTag(tag: *const c_char, id: *mut c_char, room: i32, parsed: *mut i32, status: *mut Status) -> i32;
    fn uloc_toLanguageTag(id: *const c_char, tag: *mut c_char, room: i32, strict: i8, status: *mut Status) -> i32;
    fn ualoc_canonicalForm(id: *const c_char, out: *mut c_char, room: i32, status: *mut Status) -> i32;
    fn uloc_getAvailable(index: i32) -> *const c_char;
    fn uloc_countAvailable() -> i32;
    fn uenum_next(list: Handle, length: *mut i32, status: *mut Status) -> *const c_char;
    fn uenum_close(list: Handle);
    fn unumsys_open(locale: *const c_char, status: *mut Status) -> Handle;
    fn unumsys_openByName(name: *const c_char, status: *mut Status) -> Handle;
    fn unumsys_getName(system: Handle) -> *const c_char;
    fn unumsys_isAlgorithmic(system: Handle) -> i8;
    fn unumsys_close(system: Handle);
    fn ucal_getKeywordValuesForLocale(key: *const c_char, locale: *const c_char, common: i8, status: *mut Status) -> Handle;
    fn ucal_openTimeZones(status: *mut Status) -> Handle;
    fn ucal_open(zone: *const u16, length: i32, locale: *const c_char, kind: i32, status: *mut Status) -> Handle;
    fn ucal_close(calendar: Handle);
    fn ucal_setMillis(calendar: Handle, time: f64, status: *mut Status);
    fn ucal_setGregorianChange(calendar: Handle, time: f64, status: *mut Status);
    fn ucurr_getDefaultFractionDigits(currency: *const u16, status: *mut Status) -> i32;
    fn udatpg_open(locale: *const c_char, status: *mut Status) -> Handle;
    fn udatpg_getBestPatternWithOptions(generator: Handle, skeleton: *const u16, length: i32, options: i32, pattern: *mut u16, room: i32, status: *mut Status) -> i32;
    fn udatpg_close(generator: Handle);
    fn udat_open(time: i32, date: i32, locale: *const c_char, zone: *const u16, zone_length: i32, pattern: *const u16, length: i32, status: *mut Status) -> Handle;
    fn udat_setCalendar(format: Handle, calendar: Handle);
    fn udat_toPattern(format: Handle, localised: i8, pattern: *mut u16, room: i32, status: *mut Status) -> i32;
    fn udat_formatForFields(format: Handle, time: f64, text: *mut u16, room: i32, fields: Handle, status: *mut Status) -> i32;
    fn udat_close(format: Handle);
    fn ufieldpositer_open(status: *mut Status) -> Handle;
    fn ufieldpositer_next(fields: Handle, start: *mut i32, end: *mut i32) -> i32;
    fn ufieldpositer_close(fields: Handle);
    fn udtitvfmt_open(locale: *const c_char, skeleton: *const u16, length: i32, zone: *const u16, zone_length: i32, status: *mut Status) -> Handle;
    fn udtitvfmt_openResult(status: *mut Status) -> Handle;
    fn udtitvfmt_formatCalendarToResult(format: Handle, from: Handle, to: Handle, result: Handle, status: *mut Status);
    fn udtitvfmt_resultAsValue(result: Handle, status: *mut Status) -> Handle;
    fn udtitvfmt_closeResult(result: Handle);
    fn udtitvfmt_close(format: Handle);
    fn unumf_openForSkeletonAndLocale(skeleton: *const u16, length: i32, locale: *const c_char, status: *mut Status) -> Handle;
    fn unumf_openResult(status: *mut Status) -> Handle;
    fn unumf_formatDecimal(format: Handle, value: *const c_char, length: i32, result: Handle, status: *mut Status);
    fn unumf_resultAsValue(result: Handle, status: *mut Status) -> Handle;
    fn unumf_closeResult(result: Handle);
    fn unumf_close(format: Handle);
    fn uplrules_openForType(locale: *const c_char, kind: i32, status: *mut Status) -> Handle;
    fn uplrules_getKeywords(rules: Handle, status: *mut Status) -> Handle;
    fn uplrules_selectFormatted(rules: Handle, number: Handle, keyword: *mut u16, room: i32, status: *mut Status) -> i32;
    fn uplrules_close(rules: Handle);
    fn ureldatefmt_open(locale: *const c_char, numbers: Handle, width: i32, context: i32, status: *mut Status) -> Handle;
    fn ureldatefmt_openResult(status: *mut Status) -> Handle;
    fn ureldatefmt_formatToResult(format: Handle, offset: f64, unit: i32, result: Handle, status: *mut Status);
    fn ureldatefmt_formatNumericToResult(format: Handle, offset: f64, unit: i32, result: Handle, status: *mut Status);
    fn ureldatefmt_resultAsValue(result: Handle, status: *mut Status) -> Handle;
    fn ureldatefmt_closeResult(result: Handle);
    fn ureldatefmt_close(format: Handle);
    fn ufmtval_getString(value: Handle, length: *mut i32, status: *mut Status) -> *const u16;
    fn ufmtval_nextPosition(value: Handle, position: Handle, status: *mut Status) -> i8;
    fn ucfpos_open(status: *mut Status) -> Handle;
    fn ucfpos_getCategory(position: Handle, status: *mut Status) -> i32;
    fn ucfpos_getField(position: Handle, status: *mut Status) -> i32;
    fn ucfpos_getIndexes(position: Handle, start: *mut i32, end: *mut i32, status: *mut Status);
    fn ucfpos_close(position: Handle);
}

/// The letters of a pattern, in the order of `UDateFormatField`.
const DATE_FIELDS: &[u8] = b"GyMdkHmsSEDFwWahKzYeugAZvcLQqVUOXxrbB";
/// In the order of `UNumberFormatFields`.
const NUMBER_FIELDS: &[u8] = b"ifdenxgc%lsuk";
const CATEGORY_DATE: i32 = 1;
const CATEGORY_NUMBER: i32 = 2;
const CATEGORY_INTERVAL: i32 = 0x1005;
const MATCH_HOUR_LENGTH: i32 = 1 << 11;
const STYLE_NONE: i32 = -1;
const STYLE_PATTERN: i32 = -2;
const CAPITALISATION_NONE: i32 = 256;

/// The result of a call which reports an error through its last argument.
fn call<T>(run: impl FnOnce(*mut Status) -> T) -> Option<T> {
    let mut status = 0;
    let value = run(&mut status);
    (status <= 0).then_some(value)
}

/// Text from a call that says how much room it needs.
fn wide(mut run: impl FnMut(*mut u16, i32, *mut Status) -> i32) -> Option<Vec<u16>> {
    let mut text = vec![0; 128];
    loop {
        let mut status = 0;
        let length = run(text.as_mut_ptr(), text.len() as i32, &mut status) as usize;
        // A result which does not fit is an error too.
        if status > 0 && length <= text.len() {
            return None;
        }
        if length <= text.len() {
            text.truncate(length);
            return Some(text);
        }
        text = vec![0; length + 1];
    }
}

fn narrow(mut run: impl FnMut(*mut c_char, i32, *mut Status) -> i32) -> Option<CString> {
    let mut text = vec![0_u8; 512];
    let length = call(|status| run(text.as_mut_ptr().cast(), text.len() as i32, status))? as usize;
    text.truncate(length);
    CString::new(text).ok()
}

unsafe fn string(text: *const c_char) -> Option<String> {
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned())
}

/// Something of ICU's, with what frees it.
struct Owned(Handle, unsafe extern "C" fn(Handle));

impl Owned {
    fn new(close: unsafe extern "C" fn(Handle), open: impl FnOnce(*mut Status) -> Handle) -> Option<Self> {
        let handle = call(open)?;
        (!handle.is_null()).then_some(Self(handle, close))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { (self.1)(self.0) }
    }
}

fn names(open: impl FnOnce(*mut Status) -> Handle) -> Option<Vec<String>> {
    let list = Owned::new(uenum_close, open)?;
    let mut names = Vec::new();
    while let Some(name) = unsafe { string(call(|status| uenum_next(list.0, null_mut(), status))?) } {
        names.push(name);
    }
    Some(names)
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// ICU's own name for a locale.
fn locale(tag: &str) -> Option<CString> {
    let tag = CString::new(tag).ok()?;
    narrow(|id, room, status| unsafe { uloc_forLanguageTag(tag.as_ptr(), id, room, null_mut(), status) })
}

fn tag(id: &CStr) -> Option<String> {
    narrow(|tag, room, status| unsafe { uloc_toLanguageTag(id.as_ptr(), tag, room, 0, status) })?.into_string().ok()
}

fn canonical(name: &str) -> Option<String> {
    let id = locale(name)?;
    tag(&narrow(|out, room, status| unsafe { ualoc_canonicalForm(id.as_ptr(), out, room, status) })?)
}

fn available() -> &'static HashSet<String> {
    static ALL: OnceLock<HashSet<String>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = HashSet::new();
        for index in 0..unsafe { uloc_countAvailable() } {
            let Some(tag) = tag(unsafe { CStr::from_ptr(uloc_getAvailable(index)) }) else { continue };
            // ICU lists `zh-Hant-TW`, and knows `zh-TW` as another name for it.
            if let [language, script, region] = tag.split('-').collect::<Vec<_>>()[..]
                && script.len() == 4
            {
                all.insert(format!("{language}-{region}"));
            }
            all.insert(tag);
        }
        all
    })
}

fn numbering(name: &str, system: &str) -> Option<String> {
    let system = if system.is_empty() {
        let id = locale(name)?;
        Owned::new(unumsys_close, |status| unsafe { unumsys_open(id.as_ptr(), status) })?
    } else {
        let system = CString::new(system).ok()?;
        Owned::new(unumsys_close, |status| unsafe { unumsys_openByName(system.as_ptr(), status) })?
    };
    if unsafe { unumsys_isAlgorithmic(system.0) } != 0 {
        return None;
    }
    unsafe { string(unumsys_getName(system.0)) }
}

fn zone(name: &str) -> Option<String> {
    static ALL: OnceLock<HashMap<String, String>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let ids = names(|status| unsafe { ucal_openTimeZones(status) }).unwrap_or_default();
        ids.into_iter().map(|id| (id.to_ascii_lowercase(), id)).collect()
    });
    all.get(&name.to_ascii_lowercase()).cloned()
}

fn pattern(name: &str, wanted: &str) -> Option<Vec<u16>> {
    let id = locale(name)?;
    if let [date, time] = wanted.as_bytes()
        && wanted.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-')
    {
        let style = |digit: &u8| if *digit == b'-' { STYLE_NONE } else { i32::from(digit - b'0') };
        let format = Owned::new(udat_close, |status| unsafe {
            udat_open(style(time), style(date), id.as_ptr(), null(), 0, null(), 0, status)
        })?;
        return wide(|text, room, status| unsafe { udat_toPattern(format.0, 0, text, room, status) });
    }
    let generator = Owned::new(udatpg_close, |status| unsafe { udatpg_open(id.as_ptr(), status) })?;
    let skeleton = units(wanted);
    wide(|text, room, status| unsafe {
        udatpg_getBestPatternWithOptions(generator.0, skeleton.as_ptr(), skeleton.len() as i32, MATCH_HOUR_LENGTH, text, room, status)
    })
}

fn currency_digits(currency: &str) -> Option<i32> {
    let mut code = units(currency);
    code.push(0);
    call(|status| unsafe { ucurr_getDefaultFractionDigits(code.as_ptr(), status) })
}

fn plural_rules(name: &str, kind: &str) -> Option<Owned> {
    let id = locale(name)?;
    Owned::new(uplrules_close, |status| unsafe { uplrules_openForType(id.as_ptr(), i32::from(kind == "ordinal"), status) })
}

enum Formatter {
    Date(Owned),
    Range(Owned, [Owned; 2]),
    Number(Owned),
    Plural(Owned, Owned),
    Relative(Owned, bool),
}

/// A calendar whose Gregorian dates go on before the sixteenth century, as JavaScript's do.
fn calendar(id: &CStr, zone: &[u16]) -> Option<Owned> {
    let calendar = Owned::new(ucal_close, |status| unsafe { ucal_open(zone.as_ptr(), zone.len() as i32, id.as_ptr(), 0, status) })?;
    // Other calendars have no such change.
    let _ = call(|status| unsafe { ucal_setGregorianChange(calendar.0, -8.64e15, status) });
    Some(calendar)
}

fn number_formatter(id: &CStr, skeleton: &str) -> Option<Owned> {
    let skeleton = units(skeleton);
    Owned::new(unumf_close, |status| unsafe {
        unumf_openForSkeletonAndLocale(skeleton.as_ptr(), skeleton.len() as i32, id.as_ptr(), status)
    })
}

impl Formatter {
    fn open(operation: u32, request: &str) -> Option<Self> {
        // The first two lines are for a device whose settings can change.
        let mut lines = request.split('\n').skip(2);
        let id = locale(lines.next()?)?;
        let mut line = || lines.next();
        Some(match operation {
            10..=12 => {
                let zone = units(line()?);
                let pattern = units(line()?);
                if operation == 12 {
                    let calendars = [calendar(&id, &zone)?, calendar(&id, &zone)?];
                    let format = Owned::new(udtitvfmt_close, |status| unsafe {
                        udtitvfmt_open(id.as_ptr(), pattern.as_ptr(), pattern.len() as i32, zone.as_ptr(), zone.len() as i32, status)
                    })?;
                    return Some(Self::Range(format, calendars));
                }
                let format = Owned::new(udat_close, |status| unsafe {
                    udat_open(STYLE_PATTERN, STYLE_PATTERN, id.as_ptr(), zone.as_ptr(), zone.len() as i32, pattern.as_ptr(), pattern.len() as i32, status)
                })?;
                let calendar = calendar(&id, &zone)?;
                unsafe { udat_setCalendar(format.0, calendar.0) };
                Self::Date(format)
            }
            13 | 14 => Self::Number(number_formatter(&id, line()?)?),
            15 | 16 => {
                let width = line()?.parse().ok()?;
                let format = Owned::new(ureldatefmt_close, |status| unsafe {
                    ureldatefmt_open(id.as_ptr(), null_mut(), width, CAPITALISATION_NONE, status)
                })?;
                Self::Relative(format, line()? == "auto")
            }
            17 => {
                let rules = Owned::new(uplrules_close, |status| unsafe {
                    uplrules_openForType(id.as_ptr(), i32::from(line().is_some_and(|kind| kind == "ordinal")), status)
                })?;
                Self::Plural(rules, number_formatter(&id, line()?)?)
            }
            _ => return None,
        })
    }

    fn format(&self, operation: u32, value: &str) -> Option<String> {
        match self {
            Self::Date(format) => {
                let time = value.parse().ok()?;
                let fields = Owned::new(ufieldpositer_close, |status| unsafe { ufieldpositer_open(status) })?;
                let text = wide(|text, room, status| unsafe { udat_formatForFields(format.0, time, text, room, fields.0, status) })?;
                if operation == 10 {
                    return String::from_utf16(&text).ok();
                }
                let (mut parts, mut start, mut end) = (Vec::new(), 0, 0);
                loop {
                    let field = unsafe { ufieldpositer_next(fields.0, &mut start, &mut end) };
                    let Ok(field) = usize::try_from(field) else { break };
                    if let Some(&letter) = DATE_FIELDS.get(field) {
                        parts.push((start as usize, end as usize, letter.into()));
                    }
                }
                Some(with_parts(&text, parts, &[]))
            }
            Self::Range(format, calendars) => {
                let result = Owned::new(udtitvfmt_closeResult, |status| unsafe { udtitvfmt_openResult(status) })?;
                for (calendar, time) in calendars.iter().zip(value.split(' ')) {
                    let time = time.parse().ok()?;
                    call(|status| unsafe { ucal_setMillis(calendar.0, time, status) })?;
                }
                call(|status| unsafe {
                    udtitvfmt_formatCalendarToResult(format.0, calendars[0].0, calendars[1].0, result.0, status);
                })?;
                let value = call(|status| unsafe { udtitvfmt_resultAsValue(result.0, status) })?;
                let (text, parts, sources) = read(value, CATEGORY_DATE, DATE_FIELDS)?;
                // The two ends look the same, so there is no range.
                (!sources.is_empty()).then(|| with_parts(&text, parts, &sources))
            }
            Self::Number(format) => {
                let result = format_number(format, value)?;
                let value = call(|status| unsafe { unumf_resultAsValue(result.0, status) })?;
                let (text, parts, _) = read(value, CATEGORY_NUMBER, NUMBER_FIELDS)?;
                if operation == 13 { String::from_utf16(&text).ok() } else { Some(with_parts(&text, parts, &[])) }
            }
            Self::Relative(format, auto) => {
                let (unit, offset) = value.split_once(' ')?;
                let (unit, offset) = (unit.parse().ok()?, offset.parse().ok()?);
                let result = Owned::new(ureldatefmt_closeResult, |status| unsafe { ureldatefmt_openResult(status) })?;
                let run = if *auto { ureldatefmt_formatToResult } else { ureldatefmt_formatNumericToResult };
                call(|status| unsafe { run(format.0, offset, unit, result.0, status) })?;
                let value = call(|status| unsafe { ureldatefmt_resultAsValue(result.0, status) })?;
                let (text, parts, _) = read(value, CATEGORY_NUMBER, NUMBER_FIELDS)?;
                if operation == 15 { String::from_utf16(&text).ok() } else { Some(with_parts(&text, parts, &[])) }
            }
            Self::Plural(rules, format) => {
                let result = format_number(format, value)?;
                String::from_utf16(&wide(|text, room, status| unsafe {
                    uplrules_selectFormatted(rules.0, result.0, text, room, status)
                })?)
                .ok()
            }
        }
    }
}

fn format_number(format: &Owned, value: &str) -> Option<Owned> {
    let result = Owned::new(unumf_closeResult, |status| unsafe { unumf_openResult(status) })?;
    call(|status| unsafe { unumf_formatDecimal(format.0, value.as_ptr().cast(), value.len() as i32, result.0, status) })?;
    Some(result)
}

type Parts = Vec<(usize, usize, char)>;

/// The text of a formatted value, its parts of one category, and the ends of a range.
fn read(value: Handle, category: i32, letters: &[u8]) -> Option<(Vec<u16>, Parts, Parts)> {
    let mut length = 0;
    let text = call(|status| unsafe { ufmtval_getString(value, &mut length, status) })?;
    let text = if length == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(text, length as usize) }.to_vec() };
    let position = Owned::new(ucfpos_close, |status| unsafe { ucfpos_open(status) })?;
    let (mut parts, mut sources) = (Vec::new(), Vec::new());
    while call(|status| unsafe { ufmtval_nextPosition(value, position.0, status) })? != 0 {
        let (mut start, mut end) = (0, 0);
        let field = call(|status| unsafe { ucfpos_getField(position.0, status) })?;
        call(|status| unsafe { ucfpos_getIndexes(position.0, &mut start, &mut end, status) })?;
        let (start, end) = (start as usize, end as usize);
        match call(|status| unsafe { ucfpos_getCategory(position.0, status) })? {
            found if found == category => {
                if let Some(&letter) = usize::try_from(field).ok().and_then(|field| letters.get(field)) {
                    parts.push((start, end, letter.into()));
                }
            }
            CATEGORY_INTERVAL => sources.push((start, end, if field == 0 { '<' } else { '>' })),
            _ => {}
        }
    }
    Some((text, parts, sources))
}

fn formatted(operation: u32, request: &str, value: &str) -> Option<String> {
    thread_local! {
        static OPEN: RefCell<HashMap<(u32, String), Rc<Formatter>>> = RefCell::default();
    }
    // Text and parts come from the same formatter.
    let kind = match operation { 11 => 10, 14 => 13, 16 => 15, other => other };
    let formatter = OPEN.with_borrow_mut(|open| {
        if let Some(formatter) = open.get(&(kind, request.to_owned())) {
            return Some(formatter.clone());
        }
        if open.len() >= 64 {
            open.clear();
        }
        let formatter = Rc::new(Formatter::open(kind, request)?);
        open.insert((kind, request.to_owned()), formatter.clone());
        Some(formatter)
    })?;
    formatter.format(operation, value)
}

pub(crate) fn intl(operation: u32, request: &str, value: &str) -> Option<String> {
    match operation {
        0 => Some(super::defaults()),
        1 => canonical(request),
        2 => available().contains(request).then(|| request.to_owned()),
        3 => numbering(request, value),
        4 => {
            let id = locale(request)?;
            names(|status| unsafe { ucal_getKeywordValuesForLocale(c"calendar".as_ptr(), id.as_ptr(), 1, status) })?.into_iter().next()
        }
        5 => zone(request),
        6 => String::from_utf16(&pattern(request, value)?).ok(),
        7 => Some(currency_digits(request)?.to_string()),
        8 => {
            let rules = plural_rules(request, value)?;
            Some(names(|status| unsafe { uplrules_getKeywords(rules.0, status) })?.join(" "))
        }
        _ => formatted(operation, request, value),
    }
}
