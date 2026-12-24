//! Text in the locale and form an app asks for, in both engines. Expected text is written by hand from
//! CLDR. Other hosts than macOS have no locale data; `ink-runtime` tests what they answer instead.
#![cfg(target_os = "macos")]
use ink_test::{WAIT, next_event, source_script, spawn};
use serde_json::{Value, json};
use std::time::Instant;

/// What `source` posts, where `T` is 13:05:09.078 UTC on 1 May 2026 and `name` gives the kind of error thrown.
fn posted(source: &str) -> Value {
    let (_runtime, events) = spawn(source_script(&format!(
        "const T = Date.UTC(2026, 4, 1, 13, 5, 9, 78), name = f => {{ try {{ f(); }} catch (error) {{ return error.name; }} }};\n{source}"
    )));
    match next_event(&events, Instant::now() + WAIT) {
        ink_runtime::Event::Message(message) => ink_test::posted(&message),
        ink_runtime::Event::Error(error) => panic!("{error}"),
        _ => panic!("nothing was posted"),
    }
}

#[test]
fn dates_follow_the_locale_and_options() {
    let report = posted(
        r#"
        const at = new Date(T), utc = { timeZone: "UTC" };
        __inkPost(JSON.stringify([
            at.toLocaleDateString("en-GB", utc), at.toLocaleDateString("en-US", utc), at.toLocaleDateString("de", utc),
            at.toLocaleString("en-GB", utc), at.toLocaleTimeString("en-US", utc),
            at.toLocaleDateString("en-GB", { ...utc, dateStyle: "long" }), at.toLocaleTimeString("en-GB", { ...utc, timeStyle: "short" }),
            at.toLocaleDateString("fr", { ...utc, weekday: "long", month: "long", day: "numeric" }),
            at.toLocaleTimeString("en-GB", { ...utc, hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3 }),
            at.toLocaleTimeString("en-GB", { ...utc, timeStyle: "short", hour12: true }),
            at.toLocaleTimeString("en-US", { ...utc, timeStyle: "short", hourCycle: "h23" }),
            new Date(NaN).toLocaleString("en-GB"), [at].toLocaleString("de", { ...utc, dateStyle: "medium" }),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            "01/05/2026", "5/1/2026", "1.5.2026", "01/05/2026, 13:05:09", "1:05:09 PM", "1 May 2026", "13:05",
            "vendredi 1 mai", "13:05:09.078", "1:05 pm", "13:05", "Invalid Date", "01.05.2026"
        ])
    );
}

#[test]
fn time_zones_keep_their_summer_time() {
    let report = posted(
        r#"
        const time = (at, timeZone) => new Intl.DateTimeFormat("en-GB", { timeZone, dateStyle: "short", timeStyle: "short" }).format(at);
        // One second before and at the moment when the clocks change.
        const spring = Date.UTC(2026, 2, 29, 1), autumn = Date.UTC(2026, 9, 25, 1);
        __inkPost(JSON.stringify([
            time(spring - 1000, "Europe/London"), time(spring, "Europe/London"),
            time(autumn - 1000, "Europe/London"), time(autumn, "Europe/London"),
            time(T, "America/New_York"), time(T, "Asia/Kolkata"), time(T, "Pacific/Kiritimati"), time(T, "-03:30"),
            new Intl.DateTimeFormat("en", { timeZone: "europe/LONDON" }).resolvedOptions().timeZone,
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            "29/03/2026, 00:59", "29/03/2026, 02:00", "25/10/2026, 01:59", "25/10/2026, 01:00", "01/05/2026, 09:05",
            "01/05/2026, 18:35", "02/05/2026, 03:05", "01/05/2026, 09:35", "Europe/London"
        ])
    );
}

// Newer locale data puts thin spaces around the dash, which Android 14 does not have.
#[test]
fn dates_come_in_parts_and_ranges() {
    let report = posted(
        r#"
        const format = new Intl.DateTimeFormat("en-GB", { timeZone: "UTC", day: "numeric", month: "short", year: "numeric" });
        const day = 864e5, all = parts => parts.map(({ type, value, source }) => [type, value, ...source ? [source] : []]);
        __inkPost(JSON.stringify([
            all(format.formatToParts(T)), format.formatRange(T, T + 2 * day), all(format.formatRangeToParts(T, T + 2 * day)),
            format.formatRange(T, T + 1), format.format.call(null, 0),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            [["day", "1"], ["literal", " "], ["month", "May"], ["literal", " "], ["year", "2026"]],
            "1\u{2009}–\u{2009}3 May 2026",
            [
                ["day", "1", "startRange"], ["literal", "\u{2009}–\u{2009}", "shared"], ["day", "3", "endRange"], ["literal", " ", "shared"],
                ["month", "May", "shared"], ["literal", " ", "shared"], ["year", "2026", "shared"]
            ],
            "1 May 2026",
            "1 Jan 1970"
        ])
    );
}

#[test]
fn numbers_follow_the_locale_and_options() {
    let report = posted(
        r#"
        const money = { style: "currency", currency: "GBP" };
        __inkPost(JSON.stringify([
            (1234567.891).toLocaleString(), (1234567.891).toLocaleString("de"), (1234567.891).toLocaleString("en-IN"),
            (-1234.5).toLocaleString("en-GB", money), (-3).toLocaleString("en-GB", { ...money, currencySign: "accounting" }),
            (1234.5).toLocaleString("en", { style: "currency", currency: "JPY" }), (0.256).toLocaleString("en", { style: "percent" }),
            (80).toLocaleString("en", { style: "unit", unit: "kilometer-per-hour" }), (1234).toLocaleString("en", { notation: "compact" }),
            (5).toLocaleString("en", { signDisplay: "always" }), (5).toLocaleString("en", { minimumFractionDigits: 2 }),
            (12345).toLocaleString("en", { maximumSignificantDigits: 2, useGrouping: false }), (2.5).toLocaleString("en", { maximumFractionDigits: 0 }),
            (-0).toLocaleString("en"), (-0).toLocaleString("en", { signDisplay: "negative" }), NaN.toLocaleString("en"), (-Infinity).toLocaleString("en"),
            (2 ** 60).toLocaleString("en"), 12345678901234567890123n.toLocaleString("en"), (-5n).toLocaleString("en-GB", money),
            [1234.5, 2n].toLocaleString("de"), new Float64Array([0.5]).toLocaleString("fr"),
            new Intl.NumberFormat("en").format("12345678901234567891.5"),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            "1,234,567.891", "1.234.567,891", "12,34,567.891", "-£1,234.50", "(£3.00)", "¥1,235", "26%", "80 km/h", "1.2K",
            "+5", "5.00", "12000", "3", "-0", "0", "NaN", "-∞", "1,152,921,504,606,847,000",
            "12,345,678,901,234,567,890,123", "-£5.00", "1.234,5,2", "0,5", "12,345,678,901,234,567,891.5"
        ])
    );
}

#[test]
fn relative_times_and_plurals_follow_the_language() {
    let report = posted(
        r#"
        const relative = (tag, options, ...given) => new Intl.RelativeTimeFormat(tag, options).format(...given);
        const ordinal = new Intl.PluralRules("en", { type: "ordinal" }), polish = new Intl.PluralRules("pl");
        __inkPost(JSON.stringify([
            relative("en", {}, -1, "day"), relative("en", { numeric: "auto" }, -1, "days"), relative("de", {}, 3, "hour"), relative("en", {}, -0, "second"),
            new Intl.RelativeTimeFormat("en").formatToParts(12, "week"),
            [1, 2, 3, 4, 11, 21].map(n => ordinal.select(n)), [1, 2, 5, 1.5].map(n => polish.select(n)),
            new Intl.PluralRules("en", { minimumFractionDigits: 1 }).select(1),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([
            "1 day ago", "yesterday", "in 3 Stunden", "0 seconds ago",
            [{ "type": "literal", "value": "in " }, { "type": "integer", "value": "12", "unit": "week" }, { "type": "literal", "value": " weeks" }],
            ["one", "two", "few", "other", "other", "one"], ["one", "few", "many", "other"], "other"
        ])
    );
}

#[test]
fn wrong_locales_and_options_are_refused() {
    let report = posted(
        r#"
        const at = new Date(T);
        __inkPost(JSON.stringify([
            name(() => at.toLocaleString("e")), name(() => at.toLocaleString("en", { timeZone: "Nowhere/Here" })), name(() => at.toLocaleString("en", { hourCycle: "h25" })),
            name(() => at.toLocaleString(null)), name(() => at.toLocaleDateString("en", { timeStyle: "short" })),
            name(() => new Intl.DateTimeFormat("en", { dateStyle: "short", hour: "numeric" })), name(() => new Intl.DateTimeFormat("en").format(NaN)),
            name(() => (1).toLocaleString("en", { style: "currency" })), name(() => (1).toLocaleString("en", { style: "currency", currency: "pounds" })),
            name(() => (1).toLocaleString("en", { minimumFractionDigits: 101 })), name(() => (1).toLocaleString("en", { style: "unit", unit: "furlong" })),
            name(() => new Intl.RelativeTimeFormat("en").format(1, "fortnight")), name(() => new Intl.RelativeTimeFormat("en").format(Infinity, "day")),
            name(() => Intl.RelativeTimeFormat("en")), name(() => Intl.DateTimeFormat("en")),
        ]));
    "#,
    );
    let (range, kind) = ("RangeError", "TypeError");
    assert_eq!(report, json!([range, range, range, kind, kind, kind, range, kind, range, range, range, range, range, kind, null]));
}

#[test]
fn locales_are_canonical_and_fall_back() {
    let report = posted(
        r#"
        const locale = (...tags) => new Intl.NumberFormat(...tags).resolvedOptions().locale;
        __inkPost(JSON.stringify([
            Intl.getCanonicalLocales(["EN-gb", "iw", "zh-hant-tw", "en-GB"]), Intl.DateTimeFormat.supportedLocalesOf(["en-GB", "xx", "de-DE-u-co-phonebk"]),
            locale("de-u-nu-arab"), locale(["xx", "fr-CA"]), locale(), locale([]), Intl.DateTimeFormat().resolvedOptions().locale,
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!([["en-GB", "he", "zh-Hant-TW"], ["en-GB", "de-DE-u-co-phonebk"], "de-u-nu-arab", "fr-CA", "en-US", "en-US", "en-US"])
    );
}

#[test]
fn intl_is_found_however_a_program_looks_for_it() {
    let report = posted(
        r#"
        const from = object => object["Date" + "TimeFormat"], { NumberFormat } = Intl;
        __inkPost(JSON.stringify([
            typeof Intl, typeof globalThis.Intl, "Intl" in globalThis, Object.prototype.toString.call(Intl), Object.keys(Intl),
            typeof from(Intl), new NumberFormat("de").format(0.5), typeof Intl.ListFormat, typeof Intl.Segmenter, typeof Intl.DisplayNames,
            new Date(T)["toLocale" + (T ? "Date" : "Time") + "String"]("en-GB", { timeZone: "UTC" }),
        ]));
    "#,
    );
    assert_eq!(
        report,
        json!(["object", "object", true, "[object Intl]", [], "function", "0,5", "undefined", "undefined", "undefined", "01/05/2026"])
    );
}
