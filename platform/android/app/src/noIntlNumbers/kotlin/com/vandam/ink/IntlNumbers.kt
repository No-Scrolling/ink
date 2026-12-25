package com.vandam.ink

import android.icu.util.ULocale

internal object IntlNumbers {
    fun data(_operation: Int, _request: String, _value: String): String? = null
    // Also built into apps without `Intl`, which have none of its types.
    fun open(_kind: Int, _locale: ULocale, _rest: String): Nothing? = null
}
