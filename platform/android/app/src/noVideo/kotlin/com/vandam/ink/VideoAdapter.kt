package com.vandam.ink

import android.app.Activity
import android.widget.FrameLayout

internal fun createVideoAdapter(
    _activity: Activity,
    _root: FrameLayout,
    _updateController: (Long, String) -> Unit,
    _bundle: InkBundle,
    _clock: PlaybackClock,
): VideoAdapter? = null
