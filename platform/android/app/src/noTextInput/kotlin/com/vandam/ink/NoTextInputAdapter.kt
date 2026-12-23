package com.vandam.ink

import android.app.Activity
import android.graphics.Typeface
import android.view.ViewGroup

internal fun createTextInputAdapter(
    _activity: Activity,
    _container: ViewGroup,
    _onEdit: TextEditHandler,
    _typeface: () -> Typeface,
    _onInset: (Int) -> Unit,
    _requestFrame: () -> Unit,
    _onPixels: EditorPixelsHandler,
): TextInputAdapter? = null
