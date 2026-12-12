package com.vandam.ink

// Fast touch panels can deliver one, two or three samples between successive
// refreshes. Interpolate inside the latest measured segment, never ahead of it.
internal class DragSampler {
    private var time = 0L
    private var y = 0f
    private var interval = 0L
    private var delta = 0f
    private var steady = false

    fun reset() {
        time = 0L
        delta = 0f
        steady = false
    }

    fun record(eventNanos: Long, position: Float) {
        val step = position - y
        interval = eventNanos - time
        steady = time != 0L && interval in 3_000_000L..12_000_000L && step * delta > 0f
        delta = if (time == 0L) 0f else step
        time = eventNanos
        y = position
    }

    fun positionAt(targetNanos: Long): Float {
        if (!steady || targetNanos >= time) return y
        val lag = (time - targetNanos).coerceAtMost(minOf(interval, 8_000_000L))
        return y - delta * (lag.toFloat() / interval)
    }
}
