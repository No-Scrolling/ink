package com.vandam.ink

import android.icu.text.ConstrainedFieldPosition
import android.icu.text.FormattedValue
import android.icu.text.NumberingSystem
import android.icu.util.Calendar
import android.icu.util.ULocale
import java.text.Format
import java.util.Locale
import java.util.TimeZone

/** Formats values one way. [answer]'s operation asks for text or for its parts too. */
internal fun interface IntlFormatter {
    fun answer(operation: Int, value: String): String?
}

/**
 * Locale data and formatting for `crates/ink-runtime/native/modules`, which check and resolve what an app asks for.
 * `crates/ink-runtime/program/README.md` describes the operations. JavaScript waits for each of them.
 */
internal class InkIntl {
    private class Open(val device: String, val formatter: IntlFormatter)

    /** The formatters in use, for each kind of them. */
    private val open = Array(18) { HashMap<String, Open>() }
    private var locale: Locale? = null
    private var zone: String? = null
    private var device = ""

    @Synchronized
    fun answer(operation: Int, request: String, value: String): String? = when (operation) {
        0 -> device()
        1 -> ULocale.createCanonical(ULocale.forLanguageTag(request)).toLanguageTag()
        2 -> request.takeIf(::isAvailable)
        3 -> numbering(request, value)
        4 -> Calendar.getKeywordValuesForLocale("calendar", ULocale.forLanguageTag(request), true).firstOrNull()
        5 -> android.icu.util.TimeZone.getAvailableIDs().firstOrNull { it.equals(request, ignoreCase = true) }
        6 -> IntlDates.pattern(ULocale.forLanguageTag(request), value)
        7, 8 -> IntlNumbers.data(operation, request, value)
        else -> format(operation, request, value)
    }

    private fun format(operation: Int, request: String, value: String): String? {
        // Text and parts come from the same formatter.
        val kind = if (operation == 11 || operation == 14 || operation == 16) operation - 1 else operation
        val formatters = open[kind]
        val found = formatters[request] ?: run {
            // The first two lines are the settings that the request was made for.
            val (first, second, tag, rest) = request.split('\n', limit = 4)
            val locale = ULocale.forLanguageTag(tag)
            val made = if (kind < 13) IntlDates.open(kind, locale, rest) else IntlNumbers.open(kind, locale, rest)
            if (formatters.size >= 32) formatters.clear()
            Open(if (first.isEmpty()) "" else "$first\n$second", made ?: return null).also { formatters[request] = it }
        }
        if (found.device.isNotEmpty() && found.device != device()) return null
        return found.formatter.answer(operation, value)
    }

    /** The device's locale and time zone, which its owner can change while the app runs. */
    private fun device(): String {
        val locale = Locale.getDefault(Locale.Category.FORMAT)
        val zone = TimeZone.getDefault().id
        if (locale != this.locale || zone != this.zone) {
            this.locale = locale
            this.zone = zone
            device = "${locale.stripExtensions().toLanguageTag()}\n$zone"
        }
        return device
    }

    private fun isAvailable(tag: String): Boolean {
        val name = tag.replace('-', '_')
        val region = name.substringAfter('_', "")
        // ICU lists `zh_Hant_TW`, and knows `zh_TW` as another name for it.
        val isShort = region.length == 2 || region.length == 3
        return ULocale.getAvailableLocales().any {
            it.name == name || isShort && it.script.isNotEmpty() && it.country == region && it.language == name.substringBefore('_')
        }
    }

    private fun numbering(tag: String, name: String): String? {
        val system = if (name.isEmpty()) NumberingSystem.getInstance(ULocale.forLanguageTag(tag)) else NumberingSystem.getInstanceByName(name)
        return system?.takeIf { !it.isAlgorithmic }?.name
    }
}

/** Text after the runs that its parts make: a letter for the kind of each, and its length. */
internal class IntlParts(private val text: String) {
    private val letters = CharArray(text.length) { 'l' }
    private var sources: CharArray? = null

    /** A part inside another must come after it. */
    fun add(start: Int, end: Int, letter: Char) = letters.fill(letter, start, end)

    /** Which end of a range some of the text is from. */
    fun from(start: Int, end: Int, source: Char) {
        (sources ?: CharArray(text.length) { '=' }.also { sources = it }).fill(source, start, end)
    }

    val hasSources get() = sources != null

    override fun toString() = buildString {
        var start = 0
        for (at in 1..letters.size) {
            if (at < letters.size && letters[at] == letters[start] && sources?.let { it[at] == it[start] } != false) continue
            sources?.let { append(it[start]) }
            append(letters[start]).append(at - start)
            start = at
        }
        append('\n').append(text)
    }

    companion object {
        /** The parts of a value whose fields have a letter. `add` takes each other field. */
        inline fun of(value: FormattedValue, letterOf: (Format.Field) -> Char?, other: IntlParts.(ConstrainedFieldPosition) -> Unit = {}): IntlParts {
            val parts = IntlParts(value.toString())
            val position = ConstrainedFieldPosition()
            val found = ArrayList<Triple<Int, Int, Char>>()
            while (value.nextPosition(position)) {
                val letter = letterOf(position.field)
                if (letter == null) parts.other(position) else found.add(Triple(position.start, position.limit, letter))
            }
            for ((start, end, letter) in found.sortedByDescending { it.second - it.first }) parts.add(start, end, letter)
            return parts
        }
    }
}
