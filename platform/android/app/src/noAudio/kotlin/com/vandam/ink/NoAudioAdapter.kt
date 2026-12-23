package com.vandam.ink

import android.app.Activity

internal fun createAudioAdapter(
    _activity: Activity,
    _bundle: InkBundle,
    _clock: PlaybackClock,
    _processing: AudioProcessing,
    _updateController: (Long, String) -> Unit,
): AudioAdapter? = null
