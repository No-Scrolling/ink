package com.vandam.ink

import android.icu.number.FractionPrecision
import android.icu.number.IntegerWidth
import android.icu.number.LocalizedNumberFormatter
import android.icu.number.Notation
import android.icu.number.NumberFormatter
import android.icu.number.Precision
import android.icu.number.Scale
import android.icu.text.DisplayContext
import android.icu.text.FormattedValue
import android.icu.text.NumberFormat
import android.icu.text.PluralRules
import android.icu.text.RelativeDateTimeFormatter
import android.icu.util.Currency
import android.icu.util.MeasureUnit
import android.icu.util.ULocale
import java.math.BigDecimal
import java.math.RoundingMode
import java.text.Format

internal object IntlNumbers {
    fun data(operation: Int, request: String, value: String): String =
        if (operation == 7) Currency.getInstance(request).defaultFractionDigits.toString()
        else plurals(ULocale.forLanguageTag(request), value).keywords.joinToString(" ")

    fun open(kind: Int, locale: ULocale, rest: String): IntlFormatter {
        if (kind == 13) {
            val format = formatter(locale, rest)
            return IntlFormatter { operation, value -> text(format.format(decimal(value)), operation == 14) }
        }
        val (first, second) = rest.split('\n', limit = 2)
        if (kind == 15) {
            val style = RelativeDateTimeFormatter.Style.entries[first.toInt()]
            val format = RelativeDateTimeFormatter.getInstance(locale, null, style, DisplayContext.CAPITALIZATION_NONE)
            return IntlFormatter { operation, value ->
                val unit = RelativeDateTimeFormatter.RelativeDateTimeUnit.entries[value[0] - '0']
                val offset = value.substring(2).toDouble()
                text(if (second == "auto") format.formatToValue(offset, unit) else format.formatNumericToValue(offset, unit), operation == 16)
            }
        }
        val rules = plurals(locale, first)
        val format = formatter(locale, second)
        return IntlFormatter { _, value -> rules.select(format.format(decimal(value))) }
    }

    private fun plurals(locale: ULocale, type: String) =
        PluralRules.forLocale(locale, if (type == "ordinal") PluralRules.PluralType.ORDINAL else PluralRules.PluralType.CARDINAL)

    /** A number as ICU takes it. `BigDecimal` keeps every digit, but has no negative zero or infinity. */
    private fun decimal(value: String): Number = when {
        value == "NaN" || value.endsWith("Infinity") -> value.toDouble()
        else -> BigDecimal(value).let { if (it.signum() == 0 && value[0] == '-') -0.0 else it }
    }

    private fun text(value: FormattedValue, withParts: Boolean) =
        if (withParts) IntlParts.of(value, ::letterOf).toString() else value.toString()

    /** Java's public classes cannot read a skeleton, so this reads the tokens that `modules/numbers.js` writes. */
    private fun formatter(locale: ULocale, skeleton: String): LocalizedNumberFormatter {
        var format = NumberFormatter.withLocale(locale)
        for (token in skeleton.split(' ')) {
            val name = token.substringBefore('/')
            val option = token.substringAfter('/', "")
            fun constant(prefix: String) = name.removePrefix(prefix).uppercase().replace('-', '_')
            format = when {
                name == "percent" -> format.unit(MeasureUnit.PERCENT)
                name == "scale" -> format.scale(Scale.byBigDecimal(BigDecimal(option)))
                name == "currency" -> format.unit(Currency.getInstance(option))
                name == "unit" -> format.unit(MeasureUnit.forIdentifier(option))
                name == "compact-short" -> format.notation(Notation.compactShort())
                name == "compact-long" -> format.notation(Notation.compactLong())
                name == "scientific" -> format.notation(Notation.scientific())
                name == "engineering" -> format.notation(Notation.engineering())
                name == "integer-width" -> format.integerWidth(IntegerWidth.zeroFillTo(option.length - 1))
                name.startsWith("unit-width-") -> format.unitWidth(NumberFormatter.UnitWidth.valueOf(constant("unit-width-")))
                name.startsWith("group-") -> format.grouping(NumberFormatter.GroupingStrategy.valueOf(constant("group-")))
                name.startsWith("sign-") -> format.sign(NumberFormatter.SignDisplay.valueOf(constant("sign-")))
                name.startsWith("rounding-mode-") -> format.roundingMode(RoundingMode.valueOf(constant("rounding-mode-")))
                else -> format.precision(precision(token))
            }
        }
        return format
    }

    private fun precision(token: String): Precision {
        val parts = token.split('/')
        val first = parts[0]
        var precision = when {
            first == "precision-increment" -> Precision.increment(BigDecimal(parts[1]))
            first == "precision-integer" -> Precision.integer()
            first[0] == '.' -> Precision.minMaxFraction(first.count { it == '0' }, first.length - 1)
            else -> Precision.minMaxSignificantDigits(first.count { it == '@' }, first.length)
        }
        for (part in parts.drop(1)) {
            if (part == "w") precision = precision.trailingZeroDisplay(NumberFormatter.TrailingZeroDisplay.HIDE_IF_WHOLE)
            else if (part[0] == '@') {
                val priority = if (part.last() == 'r') NumberFormatter.RoundingPriority.RELAXED else NumberFormatter.RoundingPriority.STRICT
                precision = (precision as FractionPrecision).withSignificantDigits(part.count { it == '@' }, part.length - 1, priority)
            }
        }
        return precision
    }

    private fun letterOf(field: Format.Field): Char? = when (field) {
        NumberFormat.Field.INTEGER -> 'i'
        NumberFormat.Field.FRACTION -> 'f'
        NumberFormat.Field.DECIMAL_SEPARATOR -> 'd'
        NumberFormat.Field.GROUPING_SEPARATOR -> 'g'
        NumberFormat.Field.EXPONENT_SYMBOL -> 'e'
        NumberFormat.Field.EXPONENT_SIGN -> 'n'
        NumberFormat.Field.EXPONENT -> 'x'
        NumberFormat.Field.SIGN -> 's'
        NumberFormat.Field.PERCENT -> '%'
        NumberFormat.Field.CURRENCY -> 'c'
        NumberFormat.Field.MEASURE_UNIT -> 'u'
        NumberFormat.Field.COMPACT -> 'k'
        else -> null
    }
}
