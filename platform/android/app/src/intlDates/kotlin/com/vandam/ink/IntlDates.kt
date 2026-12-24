package com.vandam.ink

import android.icu.text.DateFormat
import android.icu.text.DateIntervalFormat
import android.icu.text.DateTimePatternGenerator
import android.icu.text.SimpleDateFormat
import android.icu.util.Calendar
import android.icu.util.GregorianCalendar
import android.icu.util.TimeZone
import android.icu.util.ULocale
import android.provider.Settings
import java.text.AttributedCharacterIterator
import java.text.FieldPosition
import java.util.Date

internal object IntlDates {
    /** Adds the clock to the device's locale if its owner chose one. Otherwise the locale has its usual clock. */
    fun withClock(device: String): String {
        val cycle = when (Settings.System.getString(InkApplication.context.contentResolver, Settings.System.TIME_12_24)) {
            "24" -> "h23"
            "12" -> "h12"
            else -> return device
        }
        return device.replaceFirst("\n", "-u-hc-$cycle\n")
    }

    /** The pattern for a date style and a time style, each a digit or `-`, or for a skeleton. */
    fun pattern(locale: ULocale, wanted: String): String {
        if (wanted.length == 2 && wanted.all { it == '-' || it in '0'..'3' }) {
            val (date, time) = wanted.map { if (it == '-') DateFormat.NONE else it - '0' }
            return (DateFormat.getDateTimeInstance(date, time, locale) as SimpleDateFormat).toPattern()
        }
        return DateTimePatternGenerator.getInstance(locale).getBestPattern(wanted, DateTimePatternGenerator.MATCH_HOUR_FIELD_LENGTH)
    }

    fun open(kind: Int, locale: ULocale, rest: String): IntlFormatter {
        val (zone, pattern) = rest.split('\n', limit = 2)
        return if (kind == 12) range(locale, zone, pattern) else date(locale, zone, pattern)
    }

    /** A calendar whose Gregorian dates go on before the sixteenth century, as JavaScript's do. */
    private fun calendar(locale: ULocale, zone: String) = Calendar.getInstance(TimeZone.getTimeZone(zone), locale).also {
        if (it is GregorianCalendar) it.gregorianChange = Date(Long.MIN_VALUE)
    }

    private fun date(locale: ULocale, zone: String, pattern: String): IntlFormatter {
        val format = SimpleDateFormat(pattern, locale)
        format.calendar = calendar(locale, zone)
        // Java has one field for a year and for its name in a cycle.
        val year = if ('y' in pattern || 'U' !in pattern) 'y' else 'U'
        return IntlFormatter { operation, value ->
            val time = Date(value.toLong())
            if (operation == 10) return@IntlFormatter format.format(time, StringBuffer(), FieldPosition(0)).toString()
            val text = format.formatToCharacterIterator(time)
            val parts = IntlParts(buildString { var c = text.first(); while (c != AttributedCharacterIterator.DONE) { append(c); c = text.next() } })
            text.first()
            while (text.index < text.endIndex) {
                val end = text.runLimit
                text.attributes.keys.firstNotNullOfOrNull { letterOf(it, year) }?.let { parts.add(text.runStart, end, it) }
                text.index = end
            }
            parts.toString()
        }
    }

    private fun range(locale: ULocale, zone: String, skeleton: String): IntlFormatter {
        val format = DateIntervalFormat.getInstance(skeleton, locale)
        val (from, to) = List(2) { calendar(locale, zone) }
        return IntlFormatter { _, value ->
            val (start, end) = value.split(' ')
            from.timeInMillis = start.toLong()
            to.timeInMillis = end.toLong()
            val parts = IntlParts.of(format.formatToValue(from, to), { letterOf(it, 'y') }) {
                // Android does not publish the name of the field for an end, the only one whose value is an index.
                (it.fieldValue as? Int)?.let { end -> from(it.start, it.limit, if (end == 0) '<' else '>') }
            }
            // Without them, both ends look the same.
            if (parts.hasSources) parts.toString() else null
        }
    }

    /** The letter that patterns have for a field. */
    private fun letterOf(field: AttributedCharacterIterator.Attribute, year: Char): Char? = when (field) {
        DateFormat.Field.ERA -> 'G'
        DateFormat.Field.YEAR -> year
        DateFormat.Field.MONTH -> 'M'
        DateFormat.Field.DAY_OF_MONTH -> 'd'
        DateFormat.Field.DAY_OF_WEEK -> 'E'
        DateFormat.Field.AM_PM, DateFormat.Field.AM_PM_MIDNIGHT_NOON, DateFormat.Field.FLEXIBLE_DAY_PERIOD -> 'a'
        DateFormat.Field.HOUR0, DateFormat.Field.HOUR1, DateFormat.Field.HOUR_OF_DAY0, DateFormat.Field.HOUR_OF_DAY1 -> 'h'
        DateFormat.Field.MINUTE -> 'm'
        DateFormat.Field.SECOND -> 's'
        DateFormat.Field.MILLISECOND -> 'S'
        DateFormat.Field.TIME_ZONE -> 'z'
        // Android has this field without publishing its name.
        else -> if (field.toString().endsWith("(related year)")) 'r' else null
    }
}
