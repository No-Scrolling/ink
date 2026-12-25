package com.vandam.ink

import android.app.Activity
import android.widget.FrameLayout

internal fun createCameraAdapter(
    _activity: Activity,
    _root: FrameLayout,
    _updateController: (Long, String) -> Unit,
    _updateReview: (Long, String?) -> Unit,
    _requestOpen: (Long) -> Unit,
): CameraAdapter? = null
