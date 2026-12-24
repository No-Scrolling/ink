package com.vandam.ink

import android.icu.util.ULocale

internal object IntlDates {
    fun withClock(device: String) = device
    fun pattern(_locale: ULocale, _wanted: String): String? = null
    // Also built into apps without `Intl`, which have none of its types.
    fun open(_kind: Int, _locale: ULocale, _rest: String): Nothing? = null
}
