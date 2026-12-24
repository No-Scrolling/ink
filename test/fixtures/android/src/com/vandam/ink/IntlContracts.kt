package com.vandam.ink

import android.app.Instrumentation
import android.content.Context
import android.os.ParcelFileDescriptor
import java.util.Locale
import java.util.TimeZone

/** Stands in for the application class, which loads Ink's native library. */
internal object InkApplication {
    lateinit var context: Context
}

/** Asks the production adapter as the runtime does. Expected text is written by hand from CLDR. */
internal class IntlContracts(private val instrumentation: Instrumentation) {
    private val intl = InkIntl()

    fun run(test: (String, () -> Unit) -> Unit) {
        InkApplication.context = instrumentation.targetContext
        test("dates follow their pattern, language, time zone and its summer time", ::dates)
        test("styles and fields become the locale's patterns", ::patterns)
        test("dates and ranges show which text is which field", ::dateParts)
        test("numbers, money, percentages and units follow the locale", ::numbers)
        test("numbers keep their digits, sign and rounding", ::digits)
        test("relative times and plurals follow the language", ::relativeTimes)
        test("time zones and numbering systems are looked up in the device's data", ::lookups)
        test("a formatter for the device's settings gives way when they change", ::deviceSettings)
        test("the device's locale has the clock that its owner chose", ::deviceClock)
    }

    private fun equal(expected: Any?, actual: Any?) = check(expected == actual) { "Expected <$expected>, got <$actual>" }

    // A request starts with the device settings it was made for, which are blank where the app chose its own.
    private fun date(locale: String, zone: String, pattern: String, time: Long, operation: Int = 10) =
        intl.answer(operation, "\n\n$locale\n$zone\n$pattern", time.toString())
    private fun range(locale: String, skeleton: String, start: Long, end: Long) =
        intl.answer(12, "\n\n$locale\nUTC\n$skeleton", "$start $end")
    private fun number(locale: String, skeleton: String, value: String, operation: Int = 13) =
        intl.answer(operation, "\n\n$locale\n$skeleton", value)

    private fun dates() {
        equal("1 May 2026, 14:05:09", date("en-GB", "Europe/London", "d MMMM y, HH:mm:ss", MAY))
        equal("9:05 AM", date("en-US", "America/New_York", "h:mm a", MAY))
        equal("25 Dezember 2026, 01:00", date("de", "Europe/London", "d MMMM y, HH:mm", DECEMBER))
        // JavaScript's calendar is Gregorian before 1582 as well.
        equal("1/1/1500", date("en", "UTC", "d/M/y", -14_831_769_600_000))
        equal("٠١", date("ar-u-nu-arab", "UTC", "dd", MAY))
    }

    private fun patterns() {
        fun pattern(locale: String, wanted: String) = intl.answer(6, locale, wanted)
        equal("dd/MM/y", pattern("en-GB", "3-"))
        equal("EEEE d MMMM y", pattern("en-GB", "0-")!!.replace(",", ""))
        equal("HH:mm", pattern("en-GB", "-3"))
        equal("dd.MM.yy", pattern("de", "3-"))
        equal("M/d/y", pattern("en-US", "yMd"))
        equal("dd/MM/y", pattern("en-GB", "yMd"))
    }

    private fun dateParts() {
        equal("d2l1M3l1y4\n01 May 2026", date("en-GB", "UTC", "dd MMM y", MAY, 11))
        equal("h2l1m2l1a2l1z3\n01:05 pm UTC", date("en-GB", "UTC", "hh:mm a z", MAY, 11))
        // The month and the year belong to both ends.
        val days = checkNotNull(range("en-GB", "yMMMd", MAY, MAY + 2 * DAY))
        equal("1–3 May 2026", days.substringAfter('\n'))
        equal("<d1=l1>d1=l1=M3=l1=y4", days.substringBefore('\n'))
        equal(null, range("en-GB", "yMMMd", MAY, MAY + 1000))
    }

    private fun numbers() {
        equal("1,234.5", number("en-GB", ".0##", "1234.5"))
        equal("1.234,50\u00a0€", number("de", "currency/EUR unit-width-short .00", "1234.5"))
        equal("-£3.00", number("en-GB", "currency/GBP unit-width-short .00", "-3"))
        equal("(£3.00)", number("en-GB", "currency/GBP unit-width-short sign-accounting .00", "-3"))
        equal("25%", number("en", "percent scale/100 .", "0.25"))
        equal("80 kilometres per hour", number("en-GB", "unit/kilometer-per-hour unit-width-full-name .###", "80"))
        equal("1.2K", number("en", "compact-short ./@@r", "1234"))
        equal("12,34,567", number("hi-u-nu-latn", ".###", "1234567"))
        equal("s1c1i1g1i3d1f2\n-£1,234.50", number("en-GB", "currency/GBP unit-width-short .00", "-1234.5", 14))
        equal("2", intl.answer(7, "GBP", ""))
        equal("0", intl.answer(7, "JPY", ""))
    }

    private fun digits() {
        equal("12,345,678,901,234,567,891", number("en", ".###", "12345678901234567891"))
        equal("-0", number("en", ".###", "-0"))
        equal("NaN", number("en", ".###", "NaN"))
        equal("-∞", number("en", ".###", "-Infinity"))
        equal("+5", number("en", "sign-always .###", "5"))
        equal("2", number("en", ". rounding-mode-half-even", "2.5"))
        equal("3", number("en", ". rounding-mode-half-up", "2.5"))
        equal("007", number("en", "integer-width/+000 .###", "7"))
        equal("1235", number("en", "group-off .", "1234.6"))
        equal("120", number("en", "@@#", "120.4"))
    }

    private fun relativeTimes() {
        // The value is a unit from year, quarter, month, week, day, hour, minute and second, then a number.
        fun relative(locale: String, numeric: String, value: String, operation: Int = 15) =
            intl.answer(operation, "\n\n$locale\n0\n$numeric", value)
        equal("yesterday", relative("en", "auto", "4 -1"))
        equal("1 day ago", relative("en", "always", "4 -1"))
        equal("in 3 weeks", relative("en", "always", "3 3"))
        equal("in 0 seconds", relative("en", "always", "7 0"))
        equal("0 seconds ago", relative("en", "always", "7 -0"))
        equal("übermorgen", relative("de", "auto", "4 2"))
        equal("l3i1l6\nin 3 hours", relative("en", "always", "5 3", 16))
        fun plural(locale: String, type: String, value: String) = intl.answer(17, "\n\n$locale\n$type\n.###", value)
        equal(listOf("one", "two", "few", "other"), listOf("1", "2", "3", "11").map { plural("en", "ordinal", it) })
        equal(listOf("one", "few", "many"), listOf("1", "2", "5").map { plural("pl", "cardinal", it) })
        equal(setOf("one", "other"), intl.answer(8, "en", "cardinal")!!.split(' ').toSet())
    }

    private fun lookups() {
        equal("latn", intl.answer(3, "en", ""))
        equal("arabext", intl.answer(3, "fa", ""))
        equal(null, intl.answer(3, "en", "nosuch"))
        equal("Europe/London", intl.answer(5, "europe/london", ""))
        equal(null, intl.answer(5, "Nowhere/Here", ""))
    }

    private fun deviceSettings() = inLondon {
        equal("en-GB\nEurope/London", intl.answer(0, "", ""))
        val request = "en-GB\nEurope/London\nen-GB\nEurope/London\nHH:mm"
        equal("14:05", intl.answer(10, request, MAY.toString()))
        TimeZone.setDefault(TimeZone.getTimeZone("Asia/Tokyo"))
        equal(null, intl.answer(10, request, MAY.toString()))
        equal("en-GB\nAsia/Tokyo", intl.answer(0, "", ""))
    }

    private fun deviceClock() = inLondon {
        settings("put", "24")
        equal("en-GB-u-hc-h23\nEurope/London", intl.answer(0, "", ""))
        val request = "en-GB-u-hc-h23\nEurope/London\nen-GB\nEurope/London\nHH:mm"
        equal("14:05", intl.answer(10, request, MAY.toString()))
        settings("put", "12")
        equal(null, intl.answer(10, request, MAY.toString()))
        equal("en-GB-u-hc-h12\nEurope/London", intl.answer(0, "", ""))
        settings("delete")
        equal("en-GB\nEurope/London", intl.answer(0, "", ""))
    }

    /** Runs [test] in the United Kingdom, on a device whose owner has not chosen a clock. */
    private fun inLondon(test: () -> Unit) {
        val locale = Locale.getDefault(Locale.Category.FORMAT)
        val zone = TimeZone.getDefault()
        val clock = settings("get")
        try {
            Locale.setDefault(Locale.Category.FORMAT, Locale.UK)
            TimeZone.setDefault(TimeZone.getTimeZone("Europe/London"))
            settings("delete")
            test()
        } finally {
            Locale.setDefault(Locale.Category.FORMAT, locale)
            TimeZone.setDefault(zone)
            if (clock == "null") settings("delete") else settings("put", clock)
        }
    }

    /** Reads or changes the device's 24-hour switch. */
    private fun settings(operation: String, value: String = ""): String {
        val output = instrumentation.uiAutomation.executeShellCommand("settings $operation system time_12_24 $value".trim())
        return ParcelFileDescriptor.AutoCloseInputStream(output).bufferedReader().use { it.readText() }.trim()
    }

    private companion object {
        const val DAY = 86_400_000L
        /** 13:05:09 UTC on 1 May 2026. */
        const val MAY = 1_777_640_709_000L
        /** 01:00 UTC on 25 December 2026. */
        const val DECEMBER = 1_798_160_400_000L
    }
}
