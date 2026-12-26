package com.vandam.ink

import android.app.ActivityManager
import android.app.Instrumentation
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.session.MediaController
import android.media.session.PlaybackState
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.ViewConfiguration
import java.util.concurrent.CountDownLatch
import org.json.JSONArray
import org.json.JSONObject

/** The queue, controls, saved state and media session. */
internal class AudioContracts(private val instrumentation: Instrumentation) {
    private val context = instrumentation.targetContext

    fun run(test: (String, () -> Unit) -> Unit) {
        test("audio state coalesces changes and sends the queue only when it changes", ::queueUpdates)
        test("audio takes a new queue around the item which plays", ::updatedQueue)
        test("detached audio outlives its activity and keeps a long queue", ::detachedQueue)
        test("detached audio plays after Android stops its idle service", ::stoppedService)
        test("audio restores queues saved by earlier versions", ::savedQueues)
        test("audio external controls, attributes and usage follow the current item", ::usage)
        test("audio headset single, double and triple presses and dedicated keys", ::mediaButtons)
        test("audio joins headset presses by when they were made", ::latePresses)
        test("audio skips from the app, lock screen and headset start playback", ::skipsStartPlayback)
        test("audio previous optionally restarts and plays like the lock screen", ::previousRestarts)
        test("audio content sources play, persist and report access failures", ::contentSources)
    }

    private fun queueUpdates() {
        AudioHarness(instrumentation, "publish-contract").use { audio ->
            fun command(operation: String, payload: JSONObject = JSONObject()): Pair<List<Pair<Long, JSONObject>>, List<Pair<Long, JSONObject>>> {
                val start = instrumentation.onMain { audio.sent.size }
                var completed = 0
                instrumentation.onMain {
                    audio.playback.execute(1, operation, payload.toString()) {
                        check(it is NativeResult.Success) { "$operation failed: $it" }
                        completed = audio.sent.size
                    }
                }
                instrumentation.waitForIdleSync()
                return audio.since(start).take(completed - start) to audio.since(start)
            }
            // Edits publish one state which carries the edited queue and a new revision.
            fun edit(operation: String, payload: JSONObject, expected: List<String>, revision: Int): Int {
                val (beforeCompletion, drained) = command(operation, payload)
                equal(1, beforeCompletion.size)
                check(drained.drop(1).none { it.second.has("queue") }) { "$operation sent its queue twice" }
                val state = beforeCompletion.single().second
                equal(expected, ids(state))
                check(state.getInt("queueRevision") > revision) { "$operation kept queue revision $revision" }
                return state.getInt("queueRevision")
            }
            val activated = audio.since(0)
            equal(1, activated.size)
            equal(emptyList<String>(), ids(activated.single().second))
            var revision = activated.single().second.getInt("queueRevision")
            // The sender keeps the items it sent, so it gets only the new revision.
            val (set, setDrained) = command("setQueue", JSONObject().put("items", JSONArray(listOf(item("one"), item("two"), item("three")))).put("prepare", false))
            equal(1, set.size)
            check(setDrained.none { it.second.has("queue") }) { "setQueue echoed its queue" }
            check(set.single().second.getInt("queueRevision") > revision) { "setQueue kept queue revision $revision" }
            revision = set.single().second.getInt("queueRevision")
            revision = edit("add", JSONObject().put("items", JSONArray(listOf(item("four")))), listOf("one", "two", "three", "four"), revision)
            revision = edit("move", JSONObject().put("id", "four").put("index", 0), listOf("four", "one", "two", "three"), revision)
            revision = edit("replace", JSONObject().put("id", "four").put("item", item("four").put("title", "Renamed")), listOf("four", "one", "two", "three"), revision)
            equal("Renamed", audio.state().getJSONArray("queue").getJSONObject(0).getString("title"))
            revision = edit("remove", JSONObject().put("id", "four"), listOf("one", "two", "three"), revision)
            for ((operation, payload) in listOf("add" to JSONObject().put("items", JSONArray(listOf(item("one")))), "remove" to JSONObject().put("id", "none"),
                    "move" to JSONObject().put("id", "one").put("index", 3))) {
                val result = audio.attempt(operation, payload)
                check(result is NativeResult.Failure && result.kind == NativeErrorKind.PROTOCOL) { "$operation accepted $payload" }
            }
            equal(listOf("one", "two", "three"), ids(audio.state()))

            val (quieter, _) = command("setVolume", JSONObject().put("value", 0.25))
            equal(0.25, quieter.single().second.getDouble("volume"))

            val (shuffled, _) = command("setShuffle", JSONObject().put("value", true))
            equal(1, shuffled.size)
            equal(true, shuffled.single().second.getBoolean("shuffle"))
            equal(false, shuffled.single().second.has("queue"))
            equal(revision, shuffled.single().second.getInt("queueRevision"))

            var start = instrumentation.onMain { audio.sent.size }
            audio.activate(2)
            val attached = audio.since(start).toMap()
            equal(false, attached[1]?.has("queue") ?: false)
            equal(listOf("one", "two", "three"), ids(attached.getValue(2)))
            equal(revision, attached.getValue(2).getInt("queueRevision"))
            equal(listOf("one", "two", "three"), ids(JSONObject(audio.execute("getState", controller = 2))))

            // Preparing and playing reports the duration without sending the queue again.
            start = instrumentation.onMain { audio.sent.size }
            command("play")
            audio.status("playing")
            SystemClock.sleep(100)
            val playing = audio.since(start).map { it.second }
            check(playing.any { it.getLong("durationMs") == 30_000L }) { "Playback states never reported the source duration" }
            check(playing.none { it.has("queue") || it.getInt("queueRevision") != revision }) { "Playing resent the queue" }

            val (before, after) = instrumentation.onMain {
                val before = audio.sent.size
                audio.playback.pause()
                before to audio.sent.size
            }
            equal(before, after)
            instrumentation.waitForIdleSync()
            val drained = audio.since(before)
            equal(listOf(1L, 2L), drained.map { it.first }.sorted())
            drained.forEach { (_, value) ->
                equal(false, value.getBoolean("playWhenReady"))
                equal(false, value.has("queue"))
            }
        }
    }

    private fun updatedQueue() = AudioHarness(instrumentation, "update-contract").use { audio ->
        fun items(vararg ids: String) = JSONObject().put("items", JSONArray(ids.map { item(it) }))
        fun playing(id: String) = audio.eventually("plays $id") { it.getString("id") == id && it.getString("status") == "playing" }
        audio.setQueue(item("a"), item("b"), item("c"), item("d"), start = 1, position = 5000)
        audio.execute("play")
        playing("b")
        // The item which plays goes on wherever it is now, and the sender is not sent its own queue.
        val before = instrumentation.onMain { audio.sent.size }
        audio.execute("updateQueue", items("d", "x", "b", "c"))
        val states = audio.since(before).map { it.second }
        check(states.none { it.has("queue") || it.getString("status") != "playing" }) { "The queue interrupted what plays: $states" }
        audio.state().let {
            equal(listOf("d", "x", "b", "c"), ids(it))
            equal(2, it.getInt("index"))
            check(it.getLong("positionMs") in 5000..9000) { "Moved to ${it.getLong("positionMs")}" }
        }
        // Without it, the first left of those that came next plays from its start.
        audio.execute("updateQueue", items("c", "x", "d"))
        equal(0, playing("c").getInt("index"))
        check(audio.state().getLong("positionMs") < 4000)
        // Several items go in together, after the one which plays.
        audio.execute("add", items("e", "f").put("at", "next"))
        equal(listOf("c", "e", "f", "x", "d"), ids(audio.state()))
        // Nothing that came next is left, so playback stops.
        audio.execute("updateQueue", items("n"))
        audio.state().let {
            equal("n", it.getString("id"))
            equal(false, it.getBoolean("playWhenReady"))
        }
        // An unusable queue changes nothing.
        for (payload in listOf(items(), items("a", "a"))) check(audio.attempt("updateQueue", payload) is NativeResult.Failure)
        equal(listOf("n"), ids(audio.state()))
    }

    private fun detachedQueue() {
        val name = "detached-contract"
        val items = (0 until 5000).map { item("track-$it") }.toTypedArray()
        AudioHarness(instrumentation, name, detached = true).use { audio ->
            audio.setQueue(*items, start = 2500)
            audio.execute("play")
            audio.status("playing")
            audio.execute("next")
            audio.eventually("next of a long queue") { it.getInt("index") == 2501 && it.getString("status") == "playing" }
            // Another activity finds the running session after this one has gone.
            audio.leave()
            AudioHarness(instrumentation, name, detached = true, clear = false).let { later ->
                val state = later.state()
                equal(5000, state.getJSONArray("queue").length())
                equal(2501, state.getInt("index"))
                equal("playing", state.getString("status"))
                later.shutdown()
            }
            // A new service restores the whole queue, paused.
            AudioHarness(instrumentation, name, detached = true, clear = false).let { restored ->
                val state = restored.state()
                equal(5000, state.getJSONArray("queue").length())
                equal(2501, state.getInt("index"))
                equal("paused", state.getString("status"))
                restored.shutdown()
            }
        }
    }

    private fun stoppedService() {
        AudioHarness(instrumentation, "stopped-contract", detached = true).use { audio ->
            audio.setQueue(item("one"))
            audio.status("paused")
            // Android does this once the app has been in the background for a minute.
            context.stopService(Intent(context, InkAudioService::class.java))
            SystemClock.sleep(500)
            audio.execute("play")
            audio.eventually("plays") { it.getString("status") == "playing" && it.getLong("positionMs") > 500 }
            @Suppress("DEPRECATION")
            val service = context.getSystemService(ActivityManager::class.java).getRunningServices(10)
                .singleOrNull { it.service.className == InkAudioService::class.java.name }
            equal(true, service?.foreground)
        }
    }

    private fun savedQueues() {
        val name = "saved-contract"
        val source = "content://com.vandam.ink.contracttests.audio/"
        // The formats which earlier versions of Ink wrote.
        val saved = JSONArray(listOf("first", "second").map { id ->
            JSONObject().put("uri", source + id).put("id", id).put("source", source + id).put("title", "Title $id")
                .put("artist", "Artist").put("album", "").put("artwork", "").put("duration", 30000)
                .apply { if (id == "second") put("usage", "speech") }
        }).toString()
        val progress = JSONObject().put("index", 1).put("position", 4200).put("speed", 1.5).put("shuffle", true).put("repeat", 2).toString()
        for (legacy in listOf(true, false)) {
            AudioHarness(instrumentation, "unused-contract").use {
                val queues = context.getSharedPreferences("ink-audio-queues", Context.MODE_PRIVATE)
                val editor = queues.edit().putBoolean("skipSilence:$name", true).putBoolean("voiceBoost:$name", true)
                    .putLong("silenceSavedUs:$name", 7_000_000)
                audioQueueFile(context, name).delete()
                if (legacy) editor.putString(name, saved) else audioQueueFile(context, name).let { file ->
                    file.startWrite().apply { write(saved.toByteArray()); file.finishWrite(this) }
                }
                editor.commit()
                context.getSharedPreferences("ink-audio-progress", Context.MODE_PRIVATE).edit().putString(name, progress).commit()
            }
            if (!legacy) {
                // Effects are read once per process, so the second name only differs in its queue.
                continue
            }
            AudioHarness(instrumentation, name, clear = false).use { audio ->
                val state = audio.state()
                equal(listOf("first", "second"), ids(state))
                equal(1, state.getInt("index"))
                equal("paused", state.getString("status"))
                equal(4200L, state.getLong("positionMs"))
                equal(30000L, state.getLong("durationMs"))
                equal(1.5, state.getDouble("speed"))
                equal(true, state.getBoolean("shuffle"))
                equal("queue", state.getString("repeat"))
                equal("speech", state.getString("usage"))
                equal(true, state.getBoolean("skipSilence"))
                equal(true, state.getBoolean("voiceBoost"))
                equal(7000L, state.getLong("silenceSavedMs"))
                equal(null, context.getSharedPreferences("ink-audio-queues", Context.MODE_PRIVATE).getString(name, null))
                // Playing continues from the saved position.
                audio.execute("play")
                audio.eventually("resumes") { it.getString("status") == "playing" && it.getLong("positionMs") in 4300..8000 }
            }
        }
    }

    /** A key pressed at a time since the device started, or without one as Bluetooth sends it. */
    private fun press(controller: MediaController, code: Int, repeat: Int = 0, at: Long = 0) {
        controller.dispatchMediaButtonEvent(KeyEvent(at, at, KeyEvent.ACTION_DOWN, code, repeat))
        controller.dispatchMediaButtonEvent(KeyEvent(at, at, KeyEvent.ACTION_UP, code, 0))
    }

    /**
     * Presses a headset's button at these times and holds the main thread until each has reached the session's queue.
     * However slowly they arrive, the player then takes them and runs [then] before its wait for another can end.
     */
    private fun headset(controller: MediaController, times: List<Long>, then: () -> Unit = {}) {
        val held = CountDownLatch(1)
        val main = Handler(Looper.getMainLooper())
        main.post(held::await)
        var result: Result<Unit>? = null
        try {
            times.forEach { press(controller, KeyEvent.KEYCODE_HEADSETHOOK, at = it) }
            val deadline = SystemClock.elapsedRealtime() + 10_000
            while (true) {
                var waiting = 0
                main.looper.dump({ if ("MediaSession\$CallbackMessageHandler" in it) waiting++ }, "")
                // Each press is a key going down and up.
                if (waiting >= times.size * 2) break
                check(SystemClock.elapsedRealtime() < deadline) { "Only $waiting key events arrived for ${times.size} presses" }
                SystemClock.sleep(5)
            }
            main.post { result = runCatching(then) }
        } finally {
            held.countDown()
        }
        instrumentation.runOnMainSync {}
        checkNotNull(result).getOrThrow()
    }

    private fun headset(controller: MediaController, count: Int, then: () -> Unit = {}) =
        headset(controller, List(count) { 0L }, then)

    private fun usage() {
        val name = "usage-contract"
        AudioHarness(instrumentation, name, detached = true).use { audio ->
            audio.setQueue(item("episode").put("usage", "speech"), item("track"))
            val controller = audio.controller()
            val skips = PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS
            val seeks = PlaybackState.ACTION_REWIND or PlaybackState.ACTION_FAST_FORWARD
            fun expect(usage: String, contentType: Int) {
                audio.eventually("$usage applied") {
                    val state = controller.playbackState
                    controller.extras?.getString("com.thelightphone.audio.USAGE") == usage &&
                        controller.playbackInfo.audioAttributes.contentType == contentType &&
                        controller.playbackInfo.audioAttributes.usage == AudioAttributes.USAGE_MEDIA &&
                        state != null && (state.actions and skips != 0L) == (usage == "music") &&
                        (state.actions and seeks != 0L) == (usage == "speech")
                }
            }
            expect("speech", AudioAttributes.CONTENT_TYPE_SPEECH)
            equal("speech", audio.state().getString("usage"))
            audio.execute("replace", JSONObject().put("id", "episode").put("item", item("episode").put("usage", "music")))
            expect("music", AudioAttributes.CONTENT_TYPE_MUSIC)
            audio.execute("replace", JSONObject().put("id", "episode").put("item", item("episode").put("usage", "speech")))
            expect("speech", AudioAttributes.CONTENT_TYPE_SPEECH)
            // Speech seeks and does not skip from outside.
            audio.execute("play")
            audio.status("playing")
            controller.transportControls.fastForward()
            audio.eventually("forward 15 seconds") { it.getLong("positionMs") in 15_000..20_000 }
            controller.transportControls.rewind()
            audio.eventually("back 15 seconds") { it.getLong("positionMs") < 5_000 }
            controller.transportControls.skipToNext()
            SystemClock.sleep(200)
            equal(0, audio.state().getInt("index"))
            audio.execute("next")
            // An item without a usage follows its session.
            expect("music", AudioAttributes.CONTENT_TYPE_MUSIC)
            equal("track", audio.eventually("skipped") { it.getInt("index") == 1 }.getString("id"))
            equal("track", controller.metadata?.getString("android.media.metadata.TITLE"))
            // An emptied queue falls back to the session's usage.
            audio.execute("replace", JSONObject().put("id", "track").put("item", item("track").put("usage", "speech")))
            expect("speech", AudioAttributes.CONTENT_TYPE_SPEECH)
            audio.execute("stop")
            audio.eventually("cleared") { it.getLong("durationMs") == 0L && controller.playbackInfo.audioAttributes.contentType == AudioAttributes.CONTENT_TYPE_MUSIC }
        }
    }

    private fun mediaButtons() {
        AudioHarness(instrumentation, "headset-contract", detached = true, options = JSONObject().put("usage", "speech")).use { audio ->
            audio.setQueue(item("a"), item("b"), item("c"), start = 1)
            val controller = audio.controller()
            fun at(description: String, index: Int, status: String = "playing") =
                audio.eventually(description) { it.getInt("index") == index && it.getString("status") == status }
            fun seek(position: Long) = audio.execute("seekTo", JSONObject().put("value", position))
            fun select(index: Int) = audio.execute("playItem", JSONObject().put("id", listOf("a", "b", "c")[index]))
            audio.status("paused")
            // One press waits to see whether another follows.
            headset(controller, 1) {
                audio.playback.execute(1, "getState", "{}") {
                    equal(false, JSONObject((it as NativeResult.Success).value).getBoolean("playWhenReady"))
                }
            }
            at("single press plays", 1)
            headset(controller, 1)
            audio.status("paused", "single press pauses")
            headset(controller, 2)
            at("double press skips next", 2)
            select(1)
            headset(controller, 3)
            at("triple press skips previous without first skipping next", 0)
            select(1)
            seek(4000)
            audio.eventually("sought") { it.getLong("positionMs") >= 4000 }
            headset(controller, 3)
            audio.eventually("triple press restarts after three seconds") { it.getInt("index") == 1 && it.getLong("positionMs") < 3000 }
            press(controller, KeyEvent.KEYCODE_MEDIA_NEXT)
            at("dedicated next", 2)
            press(controller, KeyEvent.KEYCODE_MEDIA_PREVIOUS)
            at("dedicated previous", 1)
            press(controller, KeyEvent.KEYCODE_MEDIA_PAUSE)
            audio.status("paused", "dedicated pause")
            press(controller, KeyEvent.KEYCODE_MEDIA_PLAY)
            at("dedicated play", 1)
            press(controller, KeyEvent.KEYCODE_HEADSETHOOK, repeat = 1)
            SystemClock.sleep(ViewConfiguration.getDoubleTapTimeout() + 200L)
            equal("playing", audio.state().getString("status"))
            press(controller, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD)
            audio.eventually("dedicated forward") { it.getLong("positionMs") >= 15_000 }
            press(controller, KeyEvent.KEYCODE_MEDIA_REWIND)
            audio.eventually("dedicated rewind") { it.getLong("positionMs") < 10_000 }
            select(2)
            seek(30_000)
            audio.status("ended", "end of queue")
            headset(controller, 1)
            audio.eventually("single press restarts an ended queue") { it.getString("status") == "playing" && it.getLong("positionMs") < 5000 }
            press(controller, KeyEvent.KEYCODE_MEDIA_STOP)
            audio.eventually("dedicated stop keeps the queue") {
                it.getString("status") == "paused" && it.getJSONArray("queue").length() == 3 && controller.playbackState?.state == PlaybackState.STATE_NONE
            }
        }
    }

    private fun latePresses() {
        AudioHarness(instrumentation, "late-contract", detached = true).use { audio ->
            audio.setQueue(item("a"), item("b"), item("c"), start = 1)
            val controller = audio.controller()
            fun at(description: String, index: Int, status: String) =
                audio.eventually(description) { it.getInt("index") == index && it.getString("status") == status }
            val timeout = ViewConfiguration.getDoubleTapTimeout().toLong()
            audio.status("paused")
            // Each press arrives after the player has acted on those before it.
            val first = SystemClock.uptimeMillis()
            headset(controller, listOf(first))
            at("the first press plays", 1, "playing")
            headset(controller, listOf(first + 40))
            at("a late second press skips next", 2, "playing")
            headset(controller, listOf(first + 80))
            at("a late third press skips previous", 0, "playing")
            // A busy phone hands over two slow presses at once.
            audio.execute("playItem", JSONObject().put("id", "b"))
            at("chosen", 1, "playing")
            val second = SystemClock.uptimeMillis()
            var going = false
            headset(controller, listOf(second - timeout - 100, second)) {
                audio.playback.execute(1, "getState", "{}") {
                    going = JSONObject((it as NativeResult.Success).value).getBoolean("playWhenReady")
                }
            }
            equal(false, going)
            at("two slow presses pause and play", 1, "playing")
            SystemClock.sleep(timeout + 200)
            equal(1, audio.state().getInt("index"))
        }
    }

    private fun skipsStartPlayback() {
        for (mode in listOf(false, true)) AudioHarness(instrumentation, "skip-contract", detached = mode).use { audio ->
            audio.setQueue(item("a"), item("b"), item("c"), start = 1)
            val controller = if (mode) audio.controller() else null
            fun pausedAt(index: Int, position: Long = 0) {
                audio.execute("playItem", JSONObject().put("id", listOf("a", "b", "c")[index]))
                audio.execute("pause")
                audio.execute("seekTo", JSONObject().put("value", position))
                audio.eventually("paused at $index") {
                    it.getString("status") == "paused" && it.getInt("index") == index && it.getLong("positionMs") in position..position + 500
                }
            }
            fun playsAt(description: String, index: Int) =
                audio.eventually(description) { it.getInt("index") == index && it.getString("status") == "playing" && it.getLong("positionMs") < 3000 }
            pausedAt(1)
            audio.execute("next")
            playsAt("app next plays", 2)
            pausedAt(1)
            audio.execute("previous")
            playsAt("app previous plays", 0)
            if (controller != null) {
                pausedAt(1)
                controller.transportControls.skipToNext()
                playsAt("lock screen next plays", 2)
                pausedAt(1)
                controller.transportControls.skipToPrevious()
                playsAt("lock screen previous plays", 0)
                pausedAt(1)
                headset(controller, 2)
                playsAt("headset double press plays", 2)
                pausedAt(1)
                headset(controller, 3)
                playsAt("headset triple press plays", 0)
                pausedAt(1, 4000)
                controller.transportControls.skipToPrevious()
                playsAt("previous after three seconds restarts and plays", 1)
                // Choosing a queue position from outside does not start playback.
                pausedAt(1)
                controller.transportControls.skipToQueueItem(2)
                audio.eventually("chosen paused") { it.getInt("index") == 2 && it.getString("status") == "paused" }
            }
            pausedAt(2, 1000)
            audio.execute("next")
            controller?.let {
                it.transportControls.skipToNext()
                headset(it, 2)
                SystemClock.sleep(ViewConfiguration.getDoubleTapTimeout() + 500L)
            }
            val state = audio.state()
            equal(2, state.getInt("index"))
            equal(false, state.getBoolean("playWhenReady"))
            check(state.getLong("positionMs") in 1000L..1500L) { "Skipping past the last item moved to $state" }
        }
    }

    private fun previousRestarts() {
        for (mode in listOf(false, true)) AudioHarness(instrumentation, "previous-contract", detached = mode).use { audio ->
            audio.setQueue(item("a"), item("b"), item("c"))
            val controller = if (mode) audio.controller() else null
            fun pausedAt(index: Int, position: Long) {
                audio.execute("playItem", JSONObject().put("id", listOf("a", "b", "c")[index]))
                audio.execute("pause")
                audio.execute("seekTo", JSONObject().put("value", position))
                audio.eventually("paused at $index/$position") {
                    it.getInt("index") == index && it.getString("status") == "paused" && it.getLong("positionMs") in position..position + 500
                }
            }
            fun playsAt(index: Int) = audio.eventually("previous plays $index from its start") {
                it.getInt("index") == index && it.getString("status") == "playing" && it.getLong("positionMs") < 1000
            }
            data class Case(val repeat: String, val index: Int, val position: Long, val expected: Int)
            for ((repeat, index, position, expected) in listOf(
                Case("off", 1, 4000L, 1), Case("off", 1, 1000L, 0), Case("off", 0, 1000L, 0), Case("off", 0, 4000L, 0),
                Case("queue", 0, 1000L, 2), Case("track", 1, 1000L, 0), Case("track", 1, 4000L, 1), Case("track", 0, 1000L, 0),
            )) {
                audio.execute("setRepeat", JSONObject().put("value", repeat))
                pausedAt(index, position)
                audio.execute("previous", JSONObject().put("restart", true))
                playsAt(expected)
                if (controller != null) {
                    pausedAt(index, position)
                    controller.transportControls.skipToPrevious()
                    playsAt(expected)
                }
            }
            audio.execute("setRepeat", JSONObject().put("value", "off"))
            pausedAt(1, 4000)
            audio.execute("previous")
            playsAt(0)
            pausedAt(1, 4000)
            audio.execute("previous", JSONObject().put("restart", false))
            playsAt(0)
            // Shuffled, previous returns to where next came from.
            audio.execute("setShuffle", JSONObject().put("value", true))
            audio.execute("setRepeat", JSONObject().put("value", "queue"))
            pausedAt(1, 1000)
            audio.execute("next")
            audio.eventually("shuffle next plays another") { it.getString("status") == "playing" && it.getInt("index") != 1 }
            audio.execute("previous")
            playsAt(1)
        }
    }

    private fun contentSources() {
        val source = "content://com.vandam.ink.contracttests.audio/"
        for (unsupported in listOf("ftp://example.com/track.mp3", "file:///sdcard/track.mp3", "data:audio/wav;base64,AAAA")) {
            check(runCatching { audioSourceUri(context, unsupported) { error("Unexpected asset") } }.isFailure) {
                "Unsupported audio source accepted: $unsupported"
            }
        }
        AudioHarness(instrumentation, "content-contract").use { audio ->
            val cached = cacheDirectory(context).list()?.size ?: 0
            audio.setQueue(item("content-track"))
            audio.execute("play")
            audio.eventually("content playback advances") { it.getString("status") == "playing" && it.getLong("positionMs") > 100 }
            equal(cached, cacheDirectory(context).list()?.size ?: 0)
            audio.execute("pause")
            audio.shutdown()
            AudioHarness(instrumentation, "content-contract", clear = false).use { restored ->
                val state = restored.state()
                equal(listOf("content-track"), ids(state))
                equal("${source}content-track?id=content-track", state.getString("src"))
                equal("paused", state.getString("status"))
                for (path in listOf("denied", "missing")) {
                    restored.setQueue(JSONObject().put("id", path).put("src", source + path).put("title", path))
                    val failed = restored.status("error", "$path reports a failure")
                    equal("source", failed.getJSONObject("error").getString("kind"))
                    equal(true, failed.getJSONObject("error").getBoolean("retryable"))
                }
            }
        }
    }
}
