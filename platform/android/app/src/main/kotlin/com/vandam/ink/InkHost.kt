package com.vandam.ink

import android.content.Context
import android.graphics.PixelFormat
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Choreographer
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.widget.FrameLayout
import kotlin.math.abs

internal class InkHost(
    context: Context,
    handle: Long,
    private val callbacks: Callbacks,
    private val scale: Float = 0f,
    private val windowSurface: Boolean = false,
    /** Keep a new window hidden until its first frame is presented, as a window surface does. */
    presentOnFirstDraw: Boolean = false,
) : SurfaceHolder.Callback2, AutoCloseable {
    private val holdDraw = windowSurface || presentOnFirstDraw
    interface Callbacks {
        fun beforeFrame() {}
        fun changed() {}
        fun beforeRender() {}
        fun presented() {}
        fun haptic(view: View) {}
    }

    private var handle = handle
    var surfaceAttached = false
        private set
    private var surfaceHolder: SurfaceHolder? = null
    // A window surface stays behind its starting window until the first frame is presented.
    private var pendingWindowDraw: Runnable? = null
    private val finishWindowDraw = Runnable {
        val drawingFinished = pendingWindowDraw ?: return@Runnable
        pendingWindowDraw = null
        drawingFinished.run()
        completeWindowSync()
    }
    private val handler = Handler(Looper.getMainLooper())
    // Polls renderer preparation without waiting behind the window's traversal barrier.
    private val preparationHandler = Handler.createAsync(Looper.getMainLooper())
    private var presentedFrames = 0L
    private var renderInFlight = false
    private class Move(var id: Int, var x: Float, var y: Float)
    private var motionRate = 0f
    private var requestingMotionRate = false

    private fun setMotionRate(active: Boolean) {
        if (motionRate == 0f || active == requestingMotionRate) return
        val surface = surfaceHolder?.surface ?: return
        if (surface.isValid) {
            surface.setFrameRate(if (active) motionRate else 0f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT,
                Surface.CHANGE_FRAME_RATE_ONLY_IF_SEAMLESS)
            requestingMotionRate = active
        }
    }

    private val systemGlyphRasterizer by lazy(LazyThreadSafetyMode.NONE) { SystemGlyphRasterizer() }
    val view = InkView(context).apply {
        setOnApplyWindowInsetsListener { _, insets ->
            val bounds = insets.displayCutout?.boundingRects.orEmpty()
                .flatMap { listOf(it.left, it.top, it.right, it.bottom) }.toIntArray()
            if (handle != 0L && InkNative.nativeSetDisplayCutouts(handle, bounds)) {
                requestFrame()
                callbacks.changed()
            }
            insets
        }
    }
    private val surfaceView = if (windowSurface) null else SurfaceView(context).apply {
        holder.setFormat(PixelFormat.OPAQUE)
        holder.addCallback(this@InkHost)
    }

    /** The view to place in a window. A window surface host receives the window's own surface instead. */
    val content: View = surfaceView?.let { surface ->
        FrameLayout(context).apply {
            addView(surface, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
            addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        }
    } ?: view

    init { check(handle != 0L) { "Ink could not create the runtime" } }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceHolder = holder
        if (handle == 0L || surfaceAttached) return
        val frame = holder.surfaceFrame
        val result = InkNative.nativeAttachSurface(handle, holder.surface, frame.width().coerceAtLeast(1), frame.height().coerceAtLeast(1))
        surfaceAttached = result == 1
        if (!surfaceAttached) {
            if (result == 2) {
                preparationHandler.removeCallbacks(recoverSurface)
                preparationHandler.postDelayed(recoverSurface, 1L)
            } else scheduleSurfaceRecovery()
            return
        }
        if (scale > 0f) InkNative.nativeSetViewportScale(handle, scale)
        val mode = view.display?.mode
        motionRate = mode?.alternativeRefreshRates?.maxOrNull()?.takeIf { it > mode.refreshRate } ?: 0f
        surfaceRetryDelay = 16L
        handler.removeCallbacks(recoverSurface)
        // A commit may already be ready while the renderer was preparing.
        view.requestCommitFrame()
        callbacks.changed()
        if (pendingWindowDraw != null) view.presentNow()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        if (handle == 0L || !surfaceAttached) return
        InkNative.nativeResize(handle, width, height)
        if (scale > 0f) InkNative.nativeSetViewportScale(handle, scale)
        view.requestFrame()
        callbacks.changed()
    }

    override fun surfaceRedrawNeeded(holder: SurfaceHolder) {
        view.presentNow()
    }

    // Present inside the window's draw instead of on a later vsync. A window surface must queue a
    // new buffer for every draw request, or the window manager waits a second for its sync.
    override fun surfaceRedrawNeededAsync(holder: SurfaceHolder, drawingFinished: Runnable) {
        if (view.presentNow(force = holdDraw) || !holdDraw || handle == 0L) {
            drawingFinished.run()
            if (windowSurface) completeWindowSync()
            return
        }
        handler.removeCallbacks(finishWindowDraw)
        finishWindowDraw.run()
        pendingWindowDraw = drawingFinished
        handler.postDelayed(finishWindowDraw, WINDOW_DRAW_TIMEOUT_MS)
    }

    // The window's sync can start waiting after the buffer for its draw was queued. Another frame
    // of the same content on the next vsync completes it instead of the one-second timeout.
    private fun completeWindowSync() {
        if (handle != 0L && surfaceAttached) view.requestFrame()
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        detachSurface()
        surfaceHolder = null
    }

    private fun detachSurface() {
        handler.removeCallbacksAndMessages(null)
        preparationHandler.removeCallbacksAndMessages(null)
        finishWindowDraw.run()
        renderInFlight = false
        presentedFrames = 0L
        setMotionRate(false)
        requestingMotionRate = false
        motionRate = 0f
        view.stopScrolling()
        // Also cancel a window-specific worker whose result has not reached the UI thread.
        if (handle != 0L) InkNative.nativeDetachSurface(handle)
        surfaceAttached = false
    }

    override fun close() {
        detachSurface()
        view.release()
        surfaceView?.holder?.removeCallback(this)
        handle = 0L
    }

    private val collectPresentation = Runnable {
        if (handle != 0L && surfaceAttached) InkNative.nativeCollectPresentation(handle)
    }

    private val revealImages = Runnable {
        if (handle != 0L && surfaceAttached) view.requestFrame()
    }

    private var surfaceRetryDelay = 16L
    private val recoverSurface = Runnable {
        val holder = surfaceHolder
        if (handle != 0L && holder != null && holder.surface.isValid && !surfaceAttached) surfaceCreated(holder)
    }
    private fun scheduleSurfaceRecovery() {
        handler.removeCallbacks(recoverSurface)
        handler.postDelayed(recoverSurface, surfaceRetryDelay)
        surfaceRetryDelay = (surfaceRetryDelay * 2).coerceAtMost(250L)
    }
    private val retryRender = Runnable {
        if (handle != 0L && surfaceAttached) view.requestFrame()
    }

    private val reclaimFrame = Runnable {
        if (renderInFlight && surfaceAttached && handle != 0L) {
            renderFrame()
            if (!renderInFlight && view.renderPending) view.requestCommitFrame()
        }
    }
    private val renderReady = Runnable { handler.post(reclaimFrame) }

    private fun renderFrame(interactive: Boolean = false) {
        val polling = renderInFlight
        if (!polling) {
            // A newer draw supersedes any delayed retry for a busy window.
            handler.removeCallbacks(retryRender)
            handler.removeCallbacks(revealImages)
            val imageWait = InkNative.nativeImageWaitRemaining(handle)
            if (imageWait > 0) handler.postDelayed(revealImages, imageWait)
        }
        val glyphStarted = System.nanoTime()
        var glyphs = 0
        while (true) {
            if (glyphs >= 4 || (glyphs > 0 && System.nanoTime() - glyphStarted >= 4_000_000L)) {
                handler.post(retryRender)
                return
            }
            val request = if (BuildConfig.INK_RENDER_WORKER && interactive && glyphs == 0) {
                InkNative.nativeRenderInteractive(handle, renderReady)
            } else InkNative.nativeRender(handle)
            renderInFlight = request == "pending"
            if (renderInFlight) return
            if (request == "presented") {
                presentedFrames++
                if (BuildConfig.INK_DISPLAY_TIMING) {
                    // Query the last submission even when the screen stops drawing.
                    handler.removeCallbacks(collectPresentation)
                    handler.postDelayed(collectPresentation, 100L)
                }
                if (!polling || !view.renderPending) callbacks.presented()
                // A redraw requested after this snapshot needs its own buffer.
                if (!polling) {
                    handler.removeCallbacks(finishWindowDraw)
                    finishWindowDraw.run()
                }
                return
            }
            if (request.isEmpty()) return
            if (request == "retry") {
                handler.removeCallbacks(retryRender)
                handler.postDelayed(retryRender, 16L)
                return
            }
            if (request == "surface-lost") {
                presentedFrames = 0L
                surfaceAttached = false
                scheduleSurfaceRecovery()
                return
            }

            val firstBreak = request.indexOf('\n')
            val secondBreak = request.indexOf('\n', firstBreak + 1)
            if (firstBreak < 1 || secondBreak <= firstBreak) {
                Log.e(RESOURCE_LOG_TAG, "Invalid system glyph request")
                return
            }
            val requestId = request.take(firstBreak).toLongOrNull()
            val size = request.substring(firstBreak + 1, secondBreak).toIntOrNull()
            if (requestId == null || size == null) {
                Log.e(RESOURCE_LOG_TAG, "Invalid system glyph request")
                return
            }
            val grapheme = request.substring(secondBreak + 1)
            if (!InkNative.nativeInstallSystemGlyph(
                handle,
                requestId,
                systemGlyphRasterizer.rasterise(grapheme, size) ?: IntArray(0),
            )) return
            glyphs++
        }
    }

    inner class InkView(context: Context) : View(context) {
        init { setWillNotDraw(true) }

        private inner class LongPress(val id: Int, val x: Float, val y: Float) : Runnable {
            override fun run() {
                if (handle != 0L && surfaceAttached) {
                    if (processPointerResult(InkNative.nativePointer(handle, POINTER_LONG_PRESS, id, x, y))) requestFrame()
                    postFrame()
                }
            }
        }
        private val longPresses = mutableMapOf<Int, LongPress>()

        override fun onDetachedFromWindow() {
            cancelLongPresses()
            removeCallbacks(commitFrame)
            commitFramePosted = false
            if (handle != 0L) InkNative.nativePointer(handle, MotionEvent.ACTION_CANCEL, 0, 0f, 0f)
            stopScrolling()
            super.onDetachedFromWindow()
        }

        private val choreographer = Choreographer.getInstance()
        private val viewConfiguration = ViewConfiguration.get(context)
        private val minimumFlingVelocity = viewConfiguration.scaledMinimumFlingVelocity
        private val maximumFlingVelocity = viewConfiguration.scaledMaximumFlingVelocity
        private val touchSlop = viewConfiguration.scaledTouchSlop
        private val doubleTapSlop = viewConfiguration.scaledDoubleTapSlop
        private val doubleTapTimeout = ViewConfiguration.getDoubleTapTimeout().toLong()
        private val fling = SplineFling(resources.displayMetrics.density, ViewConfiguration.getScrollFriction())
        private val scaleGestureDetector = ScaleGestureDetector(
            context,
            object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
                override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
                    if (!surfaceAttached || handle == 0L) return false
                    val result = InkNative.nativeImagePinchBegin(
                        handle,
                        detector.focusX,
                        detector.focusY,
                    )
                    pinchActive = (result and POINTER_CAPTURED) != 0
                    if (pinchActive) {
                        moveCount = 0
                        InkNative.nativePointer(handle, MotionEvent.ACTION_CANCEL, 0, 0f, 0f)
                        capturedGesture = true
                        stopFling()
                    }
                    return pinchActive
                }

                override fun onScale(detector: ScaleGestureDetector): Boolean {
                    if (!pinchActive) return false
                    val changed = processPointerResult(
                        InkNative.nativeImagePinchUpdate(
                            handle,
                            detector.scaleFactor,
                            detector.focusX,
                            detector.focusY,
                        ),
                    )
                    if (changed) requestFrame()
                    return true
                }

                override fun onScaleEnd(detector: ScaleGestureDetector) {
                    if (pinchActive) InkNative.nativeImagePinchEnd(handle)
                    pinchActive = false
                }
            },
        ).apply {
            isQuickScaleEnabled = false
            isStylusScaleEnabled = false
        }
        private var downY = 0f
        private var framePosted = false
        private var frameDelayed = false
        var renderPending = false
            private set
        private var commitFramePosted = false
        private var touchActive = false
        private val commitFrame = Runnable {
            commitFramePosted = false
            if (handle != 0L && surfaceAttached && renderPending) {
                if (canPresentCommit() && InkNative.nativeFrameReady(handle)) {
                    cancelFrame()
                    renderPending = false
                    presentFrame()
                }
                postFrame()
            }
        }
        // Each MOVE contains all active pointers. Down and up flush the previous set.
        private val pendingMoves = ArrayList<Move>(1)
        private val drag = DragSampler()
        private var canSampleScroll = false
        private var moveCount = 0
        private var queuedNanos = 0L
        private var eventNanos = 0L
        private val hasPendingMove: Boolean get() = moveCount != 0
        private var lastFlingY = 0f
        private var waitingFlingVelocity = 0
        private var capturedGesture = false
        private var pinchActive = false
        private var imageTapDownX = 0f
        private var imageTapDownY = 0f
        private var imageTapTarget = 0L
        private var previousImageTapTime = 0L
        private var previousImageTapTarget = 0L
        private var previousImageTapX = 0f
        private var previousImageTapY = 0f
        private var velocityTracker: VelocityTracker? = null
        private val frameCallback = Choreographer.FrameCallback { frameTimeNanos ->
            if (BuildConfig.INK_PRESENTATION_TIMING) Log.i("Ink", "FrameCallback ns=${System.nanoTime()}")
            callbacks.beforeFrame()
            framePosted = false
            if (!surfaceAttached || handle == 0L) {
                return@FrameCallback
            }
            // Reclaim the renderer before consuming more input. While it is busy,
            // pendingMoves and renderPending continue to track the latest state.
            if (renderInFlight) {
                renderFrame()
                if (!surfaceAttached || handle == 0L) return@FrameCallback
            }
            // A second callback can arrive before the GPU finishes the previous frame.
            // Keep pending work for the next vsync instead of blocking input dispatch.
            val target = if (frameTimeNanos == motionTime && touchActive && canSampleScroll && hasPendingMove) {
                displayTarget
            } else 0L
            if (renderInFlight || !InkNative.nativeFrameReady(handle, target, displayPeriod)) {
                postFrame()
                return@FrameCallback
            }

            // Use the latest movement when its rows are mounted. Otherwise show
            // the completed window before moving beyond it and requesting more rows.
            val pending = renderPending
            renderPending = false
            val sampledY = if (canSampleScroll && moveCount == 1 && motionTime == frameTimeNanos) {
                drag.positionAt(sampleTime)
            } else null
            val presentBeforeMove = pending && (0 until moveCount).any { index ->
                val move = pendingMoves[index]
                !InkNative.nativeCanPresentPointerMove(handle, move.id, sampledY ?: move.y)
            }
            if (presentBeforeMove) presentFrame()
            var changed = InkNative.nativeAnimateScene(handle) || (pending && !presentBeforeMove)
            val sampled = hasPendingMove
            if (sampled) changed = flushPointerMoves(sampledY) || changed
            if (pending && waitingFlingVelocity != 0) {
                when (InkNative.nativeScrollBy(handle, 1f)) {
                    SCROLL_CHANGED -> {
                        startFling(waitingFlingVelocity, frameTimeNanos)
                        changed = true
                    }
                    0 -> waitingFlingVelocity = 0
                }
            }
            val wasFlinging = !fling.isFinished
            if (fling.advance(frameTimeNanos)) {
                val y = fling.position
                val delta = y - lastFlingY
                lastFlingY = y
                if (delta != 0f) {
                    when (InkNative.nativeScrollBy(handle, delta)) {
                        SCROLL_CHANGED -> changed = true
                        SCROLL_PENDING -> {
                            waitingFlingVelocity = fling.velocity.toInt()
                            fling.stop()
                        }
                        else -> fling.stop()
                    }
                }
            }
            if (wasFlinging && fling.isFinished && BuildConfig.INK_PRESENTATION_TIMING) Log.i("Ink", "FlingFinished ns=${System.nanoTime()}")
            if (changed) {
                if (presentBeforeMove) renderPending = true
                else presentFrame(interactive = touchActive || wasFlinging)
            }
            // Reserve the next sample before scheduling any slower animation.
            // If the finger rests, the next callback returns to the animation clock.
            postFrame(sampleMotion = hasPendingMove || (sampled && touchActive && surfaceAttached))
        }

        // Take the latest sample just before Android's latch deadline. Keep the
        // original vsync time for fling integration, even if the finger lifts.
        private var motionTime = 0L
        private var sampleTime = 0L
        private var motionBudget = MIN_MOTION_BUDGET_NS
        // A lift can flush moves between vsync and the scheduled draw.
        var motionDrawAtMillis = 0L
            private set
        val scrolling: Boolean get() = canSampleScroll || !fling.isFinished || motionDrawAtMillis != 0L
        private val drawMotion = Runnable {
            motionDrawAtMillis = 0L
            val start = System.nanoTime()
            frameCallback.doFrame(motionTime)
            // Leave time for GPU completion after submission. Expand immediately
            // after expensive frames and return gradually to late sampling.
            val cost = System.nanoTime() - start + 1_500_000L
            motionBudget = maxOf(cost, motionBudget - 250_000L).coerceIn(MIN_MOTION_BUDGET_NS, 16_000_000L)
        }
        private var motionFrames = 0
        private var displayTarget = 0L
        private var displayPeriod = 0L
        private var touchStartedAt = 0L
        private var firstMotionTime = 0L
        private val resumeDrag = Runnable {
            // A real vsync takes precedence. Never repeat a position or advance a fling.
            if (motionTime == firstMotionTime && framePosted && touchActive && canSampleScroll && hasPendingMove) {
                cancelFrame()
                frameCallback.doFrame(System.nanoTime())
            }
        }
        private val motionCallback = Choreographer.VsyncCallback { data ->
            // A pending scene or image update can add a texture upload to this frame.
            val budget = if (renderPending) maxOf(motionBudget, UPDATE_BUDGET_NS) else motionBudget
            val preferred = data.preferredFrameTimeline
            val deadline = preferred.deadlineNanos
            // The LP3 driver reports presentation about four frames later.
            // Check once it can confirm the start of this drag.
            displayTarget = 0L
            motionFrames++
            if (motionFrames == 6) {
                val timelines = data.frameTimelines
                if (timelines.size > 1) {
                    displayPeriod = timelines[1].deadlineNanos - timelines[0].deadlineNanos
                    displayTarget = preferred.expectedPresentationTimeNanos
                }
            }
            if (BuildConfig.INK_DISPLAY_TIMING) {
                val now = System.nanoTime()
                val earlier = data.frameTimelines.lastOrNull { it.deadlineNanos < deadline }
                val slack = earlier?.let { it.deadlineNanos - now }
                Log.i("Ink", "MotionTimeline earlier_ns=$slack preferred_ns=${deadline - now} budget_ns=$budget")
            }
            val idle = data.frameTimeNanos - motionTime > 1_000_000_000L
            motionTime = data.frameTimeNanos
            sampleTime = deadline - SAMPLE_LEAD_NS
            var drawAt = deadline - budget
            // After idle the LP3 can deliver its second vsync almost two refreshes
            // after the first. Use the next advertised timeline if that callback is late.
            if (idle && touchActive && canSampleScroll && hasPendingMove && !renderInFlight) {
                val timelines = data.frameTimelines
                if (timelines.size > 1 && timelines[0].vsyncId == preferred.vsyncId) {
                    val period = timelines[1].deadlineNanos - deadline
                    // The first vsync can arrive just over a refresh after DOWN.
                    // Spend the remaining draw slack instead of waiting another
                    // refresh. Once that slot is gone, avoid queuing an extra frame.
                    val elapsed = motionTime - touchStartedAt
                    val late = (elapsed - period).coerceAtLeast(0L)
                    if (elapsed >= 0L && late < drawAt - motionTime && sampleTime > System.nanoTime()) {
                        firstMotionTime = motionTime
                        drawAt = minOf(drawAt, maxOf(sampleTime - late, touchStartedAt + period))
                        val nextSample = timelines[1].deadlineNanos - SAMPLE_LEAD_NS - late
                        preparationHandler.postAtTime(resumeDrag, nextSample / 1_000_000L)
                    }
                }
            }
            if (touchActive && drawAt > System.nanoTime() && !renderInFlight) {
                scheduleMotionDraw(drawAt)
            } else {
                drawMotion.run()
            }
        }

        private fun scheduleMotionDraw(atNanos: Long) {
            val atMillis = atNanos / 1_000_000L
            if (motionDrawAtMillis != 0L) {
                if (atMillis >= motionDrawAtMillis) return
                preparationHandler.removeCallbacks(drawMotion)
            }
            motionDrawAtMillis = atMillis
            preparationHandler.postAtTime(drawMotion, atMillis)
        }

        private fun cancelFrame() {
            if (!framePosted) return
            framePosted = false
            choreographer.removeFrameCallback(frameCallback)
            choreographer.removeVsyncCallback(motionCallback)
            preparationHandler.removeCallbacks(drawMotion)
            preparationHandler.removeCallbacks(resumeDrag)
            motionDrawAtMillis = 0L
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            val action = event.actionMasked
            if (BuildConfig.INK_DISPLAY_TIMING && action == MotionEvent.ACTION_MOVE) {
                queuedNanos = System.nanoTime()
                eventNanos = event.eventTimeNanos
            }
            when (action) {
                MotionEvent.ACTION_DOWN -> {
                    motionFrames = 0
                    touchStartedAt = System.nanoTime()
                    if (BuildConfig.INK_DISPLAY_TIMING) Log.i("Ink", "TouchDown event_ns=${event.eventTimeNanos} ns=$touchStartedAt")
                    touchActive = true
                    requestUnbufferedDispatch(event)
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> touchActive = false
            }
            if (action != MotionEvent.ACTION_MOVE) {
                drag.reset()
                canSampleScroll = false
            }
            val wasPinching = pinchActive
            // One-finger moves cannot start scaling with quick scale and stylus scale disabled.
            val count = event.pointerCount
            if (action != MotionEvent.ACTION_MOVE || count > 1 || wasPinching) scaleGestureDetector.onTouchEvent(event)
            if (count > 1) {
                resetImageTap()
                velocityTracker?.recycle()
                velocityTracker = null
            }
            if (wasPinching || pinchActive) {
                cancelLongPresses()
                moveCount = 0
                if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) capturedGesture = false
                postFrame()
                return true
            }
            if (action == MotionEvent.ACTION_MOVE) {
                queueMoves(event, count)
                return true
            }
            val index = event.actionIndex
            val id = event.getPointerId(index)
            val x = event.getX(index)
            val y = event.getY(index)
            var flingVelocity = 0
            var imageDoubleTap = 0
            when (action) {
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                    if (action == MotionEvent.ACTION_DOWN) {
                        cancelLongPresses()
                        stopFling()
                        downY = y
                        imageTapDownX = x
                        imageTapDownY = y
                        imageTapTarget = if (handle != 0L && surfaceAttached) {
                            InkNative.nativeImageZoomTarget(handle, x, y)
                        } else {
                            0L
                        }
                        if (imageTapTarget == 0L) resetImageTap()
                        velocityTracker?.recycle()
                        velocityTracker = VelocityTracker.obtain().also { it.addMovement(event) }
                    }
                    val press = LongPress(id, x, y)
                    longPresses[id] = press
                    postDelayed(press, ViewConfiguration.getLongPressTimeout().toLong())
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                    longPresses.remove(id)?.let(::removeCallbacks)
                    if (action == MotionEvent.ACTION_UP) {
                        if (imageTapTarget != 0L) {
                            val isSecondTap = previousImageTapTime != 0L &&
                                previousImageTapTarget == imageTapTarget &&
                                event.eventTime - previousImageTapTime <= doubleTapTimeout &&
                                !movedBeyond(x, y, previousImageTapX, previousImageTapY, doubleTapSlop)
                            if (isSecondTap) {
                                imageDoubleTap = InkNative.nativeImageDoubleTap(handle, x, y)
                                resetImageTap()
                            } else {
                                previousImageTapTime = event.eventTime
                                previousImageTapTarget = imageTapTarget
                                previousImageTapX = x
                                previousImageTapY = y
                                imageTapTarget = 0L
                            }
                        } else {
                            resetImageTap()
                        }
                        velocityTracker?.apply {
                            addMovement(event)
                            computeCurrentVelocity(1000, maximumFlingVelocity.toFloat())
                            if (abs(y - downY) > touchSlop && abs(yVelocity) >= minimumFlingVelocity) {
                                flingVelocity = -yVelocity.toInt()
                            }
                            recycle()
                        }
                        velocityTracker = null
                    }
                }
                MotionEvent.ACTION_CANCEL -> {
                    cancelLongPresses()
                    resetImageTap()
                    velocityTracker?.recycle()
                    velocityTracker = null
                }
            }
            if (handle != 0L && surfaceAttached) {
                val changed = if ((imageDoubleTap and POINTER_CAPTURED) != 0) {
                    moveCount = 0
                    processPointerResult(imageDoubleTap)
                } else {
                    val moved = flushPointerMoves()
                    val nativeAction = when (action) {
                        MotionEvent.ACTION_POINTER_DOWN -> MotionEvent.ACTION_DOWN
                        MotionEvent.ACTION_POINTER_UP -> MotionEvent.ACTION_UP
                        else -> action
                    }
                    val result = InkNative.nativePointer(handle, nativeAction, id, x, y)
                    canSampleScroll = action == MotionEvent.ACTION_DOWN && (result and POINTER_SCROLLABLE) != 0
                    processPointerResult(result) || moved
                }
                if (changed) {
                    if (action == MotionEvent.ACTION_UP && flingVelocity == 0) requestCommitFrame()
                    else requestFrame()
                }
                postFrame()
            }
            if (flingVelocity != 0 && !capturedGesture) {
                // If this refresh will show the lift, give the next refresh a full
                // frame of momentum even when UP arrived partway through this one.
                val origin = if (renderPending && motionDrawAtMillis != 0L) motionTime else System.nanoTime()
                startFling(flingVelocity, origin)
            }
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                capturedGesture = false
            }
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) performClick()
            return true
        }

        private fun queueMoves(event: MotionEvent, count: Int) {
            velocityTracker?.addMovement(event)
            val attached = handle != 0L && surfaceAttached
            if (count == 1) drag.record(event.eventTimeNanos, event.y)
            for (i in 0 until count) {
                val id = event.getPointerId(i)
                val x = event.getX(i)
                val y = event.getY(i)
                val press = longPresses[id]
                if (press != null && movedBeyond(x, y, press.x, press.y, touchSlop)) {
                    longPresses.remove(id)
                    removeCallbacks(press)
                    resetImageTap()
                }
                if (!attached) continue
                if (i == pendingMoves.size) pendingMoves.add(Move(0, 0f, 0f))
                val move = pendingMoves[i]
                move.id = id
                move.x = x
                move.y = y
            }
            if (attached) {
                moveCount = count
                postFrame()
            }
        }

        private fun flushPointerMoves(sampledY: Float? = null): Boolean {
            var changed = false
            val count = moveCount
            if (BuildConfig.INK_DISPLAY_TIMING && count > 0) {
                val lag = if (sampledY == null) 0L else drag.lagAt(sampleTime)
                Log.i("Ink", "MoveQueued ns=$queuedNanos event_ns=$eventNanos lag_ns=$lag")
            }
            moveCount = 0
            for (i in 0 until count) {
                val move = pendingMoves[i]
                val result = InkNative.nativePointer(handle, MotionEvent.ACTION_MOVE, move.id, move.x, sampledY ?: move.y)
                changed = processPointerResult(result) || changed
                canSampleScroll = count == 1 && !capturedGesture && (result and POINTER_SCROLLABLE) != 0
                // Retain the raw endpoint until the next move, pause or lift.
                if (sampledY != null && sampledY != move.y) moveCount = 1
            }
            return changed
        }

        private fun cancelLongPresses() {
            longPresses.values.forEach(::removeCallbacks)
            longPresses.clear()
        }

        private fun movedBeyond(
            x: Float,
            y: Float,
            originX: Float,
            originY: Float,
            slop: Int,
        ): Boolean {
            val deltaX = x - originX
            val deltaY = y - originY
            return deltaX * deltaX + deltaY * deltaY > slop * slop
        }

        private fun resetImageTap() {
            imageTapTarget = 0L
            previousImageTapTime = 0L
            previousImageTapTarget = 0L
        }

        private fun processPointerResult(result: Int): Boolean {
            capturedGesture = capturedGesture || (result and POINTER_CAPTURED) != 0
            if ((result and POINTER_HAPTIC) != 0) {
                callbacks.haptic(this)
            }
            if ((result and POINTER_ACTIVATED) != 0 ||
                ((result and POINTER_CHANGED) != 0 && !capturedGesture)) {
                callbacks.changed()
            }
            return (result and POINTER_CHANGED) != 0
        }

        fun requestFrame() {
            if (Looper.myLooper() != Looper.getMainLooper()) {
                post(::requestFrame)
                return
            }
            renderPending = true
            postFrame()
        }

        fun requestCommitFrame() {
            if (BuildConfig.INK_PRESENTATION_TIMING) {
                Log.i("Ink", "CommitRequested ns=${System.nanoTime()} frame_posted=${if (framePosted) 1 else 0} touch_active=${if (touchActive) 1 else 0}")
            }
            renderPending = true
            if (commitFramePosted) return
            // A completed commit can replace the queued frame once the GPU is ready.
            if (surfaceAttached && canPresentCommit()) {
                commitFramePosted = true
                post(commitFrame)
            } else {
                postFrame()
            }
        }

        /** Present a ready commit, or the current scene when [force] is set. Returns whether a frame was presented. */
        fun presentNow(force: Boolean = false): Boolean {
            if (handle == 0L || !surfaceAttached) return false
            callbacks.beforeFrame()
            if (force) renderPending = true
            if (!renderPending) return false
            if (!canPresentCommit() || !InkNative.nativeFrameReady(handle)) {
                // The next vsync presents it instead.
                postFrame()
                return false
            }
            removeCallbacks(commitFrame)
            commitFramePosted = false
            cancelFrame()
            renderPending = false
            val before = presentedFrames
            presentFrame()
            postFrame()
            // Rendering can wait for images, glyphs or the GPU without queueing a buffer.
            return presentedFrames > before
        }

        private fun canPresentCommit(): Boolean =
            !renderInFlight && !touchActive && !pinchActive && !hasPendingMove && fling.isFinished && waitingFlingVelocity == 0 &&
                !InkNative.nativeHasSceneAnimations(handle)

        private fun presentFrame(interactive: Boolean = false) {
            // Native-only scrolling can queue image loads without a touch or React commit.
            callbacks.beforeRender()
            if (BuildConfig.INK_PRESENTATION_TIMING) Log.i("Ink", "FrameStart ns=${System.nanoTime()}")
            renderFrame(interactive && presentedFrames > 0 && pendingWindowDraw == null)
        }

        fun stopScrolling() {
            stopFling()
            drag.reset()
            canSampleScroll = false
            velocityTracker?.recycle()
            velocityTracker = null
        }

        fun release() {
            cancelLongPresses()
            stopScrolling()
            removeCallbacks(commitFrame)
            commitFramePosted = false
            renderPending = false
        }

        private fun startFling(velocityY: Int, timeNanos: Long) {
            // Prepending rows shifts content coordinates; clamp travel against the live layout.
            lastFlingY = 0f
            waitingFlingVelocity = 0
            fling.start(velocityY, timeNanos)
            if (BuildConfig.INK_PRESENTATION_TIMING) Log.i("Ink", "FlingStarted velocity=$velocityY distance=${fling.distance} duration_ns=${fling.durationNanos} ns=$timeNanos")
            postFrame()
        }

        private fun postFrame(sampleMotion: Boolean = hasPendingMove) {
            if (motionRate > 0f) setMotionRate(hasPendingMove || !fling.isFinished || (touchActive && requestingMotionRate))
            val delay = when {
                renderInFlight || renderPending || sampleMotion || !fling.isFinished -> 0L
                surfaceAttached && handle != 0L -> InkNative.nativeNextSceneFrame(handle)
                else -> -1L
            }
            // Artwork may finish decoding after vsync. Give its upload the
            // same budget once both the update and fresh input are ready.
            if (motionDrawAtMillis != 0L && renderPending && hasPendingMove) {
                scheduleMotionDraw(sampleTime + SAMPLE_LEAD_NS - UPDATE_BUDGET_NS)
            }
            if (delay < 0 || (framePosted && (!frameDelayed || delay > 0))) return
            // Slow animations such as playback progress wait for their next visible step,
            // but urgent work replaces that wait with the next vsync.
            cancelFrame()
            framePosted = true
            frameDelayed = delay > 0
            if (frameDelayed) {
                choreographer.postFrameCallbackDelayed(frameCallback, delay)
            } else if (touchActive && sampleMotion) {
                choreographer.postVsyncCallback(motionCallback)
            } else {
                choreographer.postFrameCallback(frameCallback)
            }
        }

        private fun stopFling() {
            waitingFlingVelocity = 0
            fling.stop()
            moveCount = 0
            if (!renderInFlight) cancelFrame()
        }

        override fun performClick(): Boolean {
            super.performClick()
            return true
        }
    }


    private companion object {
        const val SCROLL_CHANGED = 1
        const val SCROLL_PENDING = 2
        const val POINTER_LONG_PRESS = 4
        const val POINTER_CHANGED = 1
        const val POINTER_ACTIVATED = 1 shl 1
        const val POINTER_CAPTURED = 1 shl 2
        const val POINTER_HAPTIC = 1 shl 3
        const val POINTER_SCROLLABLE = 1 shl 4
        const val RESOURCE_LOG_TAG = "InkResource"
        const val SAMPLE_LEAD_NS = 12_000_000L
        const val UPDATE_BUDGET_NS = 9_000_000L
        const val MIN_MOTION_BUDGET_NS = 6_000_000L
        const val WINDOW_DRAW_TIMEOUT_MS = 1000L
    }
}
