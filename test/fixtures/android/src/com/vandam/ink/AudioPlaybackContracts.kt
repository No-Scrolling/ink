package com.vandam.ink

import android.app.Instrumentation
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.session.PlaybackState
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.KeyEvent
import java.io.Closeable
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.math.abs
import org.json.JSONObject

/** What reaches the track: exact decoding, streaming, the cache and audio focus. */
internal class AudioPlaybackContracts(private val instrumentation: Instrumentation) {
    private val context = instrumentation.targetContext
    private val wav = wav(6)

    fun run(test: (String, () -> Unit) -> Unit) {
        test("audio plays gapless files one after another without adding or losing a sample", ::gapless)
        test("audio starts at the exact sample of a saved position", ::exactStart)
        test("audio resumes a dropped connection from where it stopped", ::droppedConnection)
        test("audio retries a failing request three times and again when asked to play", ::failingRequest)
        test("audio plays a stream without an end", ::endlessStream)
        test("audio starts a radio station before much of it is sent", ::radioStarts)
        test("audio joins a radio station again after its connection drops, and shows its titles", ::radio)
        test("audio keeps streams by item, across restarts and within its limit", ::cache)
        test("audio reports positions in media time at other speeds, never going back", ::speed)
        test("audio stays ended, and stops counting as playing, when the queue changes afterwards", ::ended)
        test("audio positions move smoothly after a seek within an item", ::seekClock)
        test("audio plays on into another sample rate at another speed", ::rates)
        test("audio reports buffering while a stream stalls, and plays on", ::stall)
        test("audio plays a DASH presentation from start to end", ::dash)
        test("audio plays the best DASH representation which the phone can decode", ::representations)
        test("audio reports hostile manifests as errors", ::hostileManifests)
        test("audio plays a file which claims an absurd gap at its end", ::absurdGap)
        test("audio keeps the phone awake only while it waits for sound to play", ::awake)
        test("audio asked to play during another app's sound asks for focus again", ::focusAgain)
        test("audio pauses and resumes as other sounds take focus", ::focus)
        test("audio shows a file's own tags where the item says nothing", ::fileTags)
        test("audio on the chip keeps its position when the chip's own count starts again", ::chipClock)
        test("audio positions go on after 2^32 frames of one track", ::longTracks)
        test("audio that ends with sound is told from audio that fades out", ::endings)
    }

    // The fixtures hold one second of a tone each, encoded by ffmpeg, as (file, rate, frames). Android
    // does not cut the end of an Ogg Opus file, which leaves 51 packets of 960 less the pre-skip of 312.
    private val formats = listOf(Triple("tone.mp3", 44_100, 44_100), Triple("tone.m4a", 44_100, 44_100),
        Triple("tone.ogg", 48_000, 51 * 960 - 312), Triple("tone.flac", 44_100, 44_100))

    private fun gapless() {
        for ((file, _, frames) in formats) AudioHarness(instrumentation, "gapless-contract", options = JSONObject().put("preloadNext", 30)).use { audio ->
            TrackSamples().use { samples ->
                audio.setQueue(item("a", file), item("b", file))
                audio.execute("play")
                audio.status("ended", "$file ends")
                equal("$file: ${2 * frames * 2} bytes", "$file: ${samples.bytes} bytes")
                equal(1, audio.state().getInt("index"))
            }
        }
    }

    /** What a Light Phone III counted, as (milliseconds, frames), for 150 MP3 frames and later 150 more. */
    private fun chipClock() {
        val clock = ChipClock(44_100, 0)
        clock.wrote(172_800)
        for ((time, count) in listOf(0L to 0L, 304L to 8_996L, 1_220L to 49_480L, 2_438L to 103_149L, 3_962L to 170_270L))
            equal(count, clock.played(count, time, false))
        // The chip ran out, and stood at zero until there was more.
        equal(172_800L, clock.played(0, 4_266, false))
        equal(172_800L, clock.played(0, 8_831, false))
        clock.wrote(345_600)
        equal(172_800L + 2_601, clock.played(2_601, 9_037, false))
        equal(172_800L + 99_621, clock.played(99_621, 11_235, false))
        // Another thread had read this one just before.
        equal(172_800L + 99_621, clock.played(99_577, 11_236, false))

        // It said that it had ended, and at first still showed the count from before.
        clock.wrote(300_000)
        clock.ended(13_000)
        clock.wrote(472_800)
        equal(300_000L, clock.played(167_624, 13_087, false))
        equal(300_000L + 12_083, clock.played(12_083, 13_490, false))

        // Taken away in the middle, with seconds still unplayed.
        val left = clock.played(0, 13_990, false) - 312_083
        check(left in 22_050..33_075) { "The position moved on by $left frames in half a second" }
        val paused = ChipClock(44_100, 0)
        paused.wrote(441_000)
        paused.played(88_200, 2_000, false)
        val moved = paused.played(0, 60_000, true) - 88_200
        check(moved in 0..11_025) { "The position moved on by $moved frames while it was paused" }
    }

    /** At 44.1 kHz an unsigned 32-bit count lasts 27 hours, 3 minutes and 12 seconds. */
    private fun longTracks() {
        val hour = 158_760_000L
        val frames = FrameCounter()
        for (hours in 0L..60L) equal(hours * hour, frames.played((hours * hour).toInt()))
        // The other thread read this one just before, once a day later and once around the start of a new count.
        equal(60 * hour, frames.played((60 * hour - 441).toInt()))
        frames.reset()
        equal(4_000_000_000, listOf(2_000_000_000, 4_000_000_000).map { frames.played(it.toInt()) }.last())
        equal(4_294_967_396, frames.played(100))
        equal(4_294_967_396, frames.played(4_294_967_200.toInt()))
        // A track that stops counting shows zero.
        frames.reset()
        equal(100_000L, frames.played(100_000))
        equal(100_000L, frames.played(0))

        val clock = ChipClock(44_100, 0)
        clock.wrote(5_000_000_000)
        equal(4_294_950_000, clock.played(4_294_950_000, 97_391_157, false))
        equal(4_294_994_100, clock.played(26_804, 97_392_157, false))
        equal(4_295_038_200, clock.played(70_904, 97_393_157, false))
    }

    private fun endings() {
        for ((file, sound) in listOf("tone.mp3" to true, "fade.mp3" to false)) {
            val extractor = MediaExtractor()
            instrumentation.context.assets.openFd(file).use { extractor.setDataSource(it) }
            val format = extractor.getTrackFormat(0)
            extractor.selectTrack(0)
            equal("$file: $sound", "$file: ${endsWithSound(extractor, format, format.getLong(MediaFormat.KEY_DURATION))}")
            extractor.release()
        }
    }

    private fun exactStart() {
        for ((file, rate, frames) in formats) AudioHarness(instrumentation, "start-contract").use { audio ->
            TrackSamples().use { samples ->
                audio.setQueue(item("a", file), position = 500)
                audio.execute("play")
                audio.status("ended", "$file ends")
                // Half a second of 16-bit mono. An MP3 seeks only to about the right frame.
                if (file.endsWith("mp3")) check(samples.bytes in rate * 4 / 5..rate * 6 / 5) { "$file wrote ${samples.bytes} bytes" }
                else equal("$file: ${(frames - rate / 2) * 2} bytes", "$file: ${samples.bytes} bytes")
            }
        }
    }

    /** The production player with addresses the adapter refuses in this build: the server is plain HTTP. */
    private inner class Streaming(cache: Boolean = false, usage: AudioUsage = AudioUsage.MUSIC) : Closeable {
        val player = instrumentation.onMain {
            AudioPlayer(context, "stream-contract", usage, cache, 0, 1000, AudioEffects.get(context, "stream-contract"))
        }

        fun play(url: String, id: String = "stream") = instrumentation.onMain {
            player.setQueue(listOf(AudioItem(id, url, id, "", "", "", null, null, Uri.parse(url))), 0, 0)
            player.prepare()
            player.play()
        }

        fun eventually(description: String, predicate: (AudioPlayer) -> Boolean) {
            val deadline = SystemClock.elapsedRealtime() + 15_000
            while (!instrumentation.onMain { predicate(player) }) {
                check(SystemClock.elapsedRealtime() < deadline) {
                    instrumentation.onMain { "$description: ${player.state} at ${player.positionMs}, ${player.failure?.message}" }
                }
                SystemClock.sleep(20)
            }
        }

        fun finish(description: String) = eventually(description) { it.state == AudioState.ENDED }

        override fun close() {
            instrumentation.onMain { player.release() }
        }
    }

    private fun droppedConnection() {
        AudioServer { _, from, request, output -> output.respond(wav, from, if (request == 1) 40_000 else Int.MAX_VALUE) }.use { server ->
            Streaming().use { stream ->
                TrackSamples().use { samples ->
                    stream.play("${server.url}/dropped.wav")
                    stream.finish("dropped stream ends")
                    equal(wav.size - 44, samples.bytes)
                    equal(listOf("/dropped.wav" to 0L, "/dropped.wav" to 40_000L), server.requests.toList())
                }
            }
        }
    }

    private fun failingRequest() {
        AudioServer { _, from, request, output ->
            if (request <= 4) output.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
            else output.respond(wav, from)
        }.use { server ->
            Streaming().use { stream ->
                val started = SystemClock.elapsedRealtime()
                stream.play("${server.url}/missing.wav")
                stream.eventually("the failure is reported") { it.failure != null }
                // The retries wait nothing, one second and two seconds.
                check(SystemClock.elapsedRealtime() - started >= 3000) { "Retried too soon" }
                equal(4, server.requests.size)
                instrumentation.onMain {
                    equal("source", stream.player.failure?.kind)
                    equal(true, stream.player.failure?.retryable)
                    stream.player.play()
                }
                stream.eventually("play tries again") { it.playing && it.failure == null }
            }
        }
    }

    private fun endlessStream() {
        val tone = context.asset("station.mp3")
        AudioServer { _, _, _, output ->
            output.write("HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nConnection: close\r\n\r\n".toByteArray())
            while (true) output.write(tone)
        }.use { server ->
            Streaming().use { stream ->
                stream.play("${server.url}/live")
                stream.eventually("a live stream plays on") { it.playing && it.positionMs > 2500 }
                instrumentation.onMain { stream.player.pause() }
                stream.eventually("a live stream pauses") { !it.playing && it.failure == null }
            }
        }
    }

    /** A station which puts [titles] between every 1,000 bytes and drops the first connection after two seconds of sound. */
    private fun station(tone: ByteArray, vararg titles: String) = AudioServer { _, _, request, connection ->
        val output = connection.buffered()
        output.write("HTTP/1.1 200 OK\r\nicy-name: Contract\r\nicy-metaint: 1000\r\nConnection: close\r\n\r\n".toByteArray())
        val text = "StreamTitle='${titles[minOf(request, titles.size) - 1]}';StreamUrl='';".toByteArray()
        val title = ByteArray((text.size + 15) / 16 * 16 + 1).also { it[0] = (it.size / 16).toByte(); text.copyInto(it, 1) }
        var sent = 0
        while (request > 1 || sent < tone.size * 2) {
            if (sent > 0 && sent % 1000 == 0) output.write(if (sent == 1000) title else byteArrayOf(0))
            output.write(tone[sent++ % tone.size].toInt())
        }
        // Closing with a part of the next frame sent, as a dropped connection does.
        output.write(tone, 0, 100)
        output.flush()
    }

    /** A station sends some seconds at once and the rest as fast as it plays, so reading far ahead is silence. */
    private fun radioStarts() {
        for (file in listOf("station.mp3", "station.aac")) {
            val tone = context.asset(file)
            AudioServer { _, _, _, output ->
                output.write("HTTP/1.1 200 OK\r\nicy-name: Contract\r\nConnection: close\r\n\r\n".toByteArray())
                var sent = 0
                while (true) {
                    output.write(tone)
                    sent += tone.size
                    if (sent > 100_000) SystemClock.sleep(tone.size / 16L)
                }
            }.use { server ->
                Streaming().use { stream ->
                    val started = SystemClock.elapsedRealtime()
                    stream.play("${server.url}/$file")
                    stream.eventually("$file is heard") { it.playing && it.positionMs > 0 }
                    val took = SystemClock.elapsedRealtime() - started
                    check(took < 4000) { "$file was heard after $took ms" }
                    stream.eventually("$file plays on") { it.playing && it.positionMs > 8000 }
                    equal(1, server.requests.size)
                }
            }
        }
    }

    private fun radio() {
        for (file in listOf("station.mp3", "station.aac")) station(context.asset(file), "Don't Stop; it's É", "").use { server ->
            Streaming().use { stream ->
                TrackSamples().use { samples ->
                    stream.play("${server.url}/$file")
                    stream.eventually("$file shows what the station plays") { it.streamTitle == "Don't Stop; it's É" }
                    stream.eventually("$file plays on after the connection drops") { it.playing && it.positionMs > 4500 }
                    stream.eventually("$file shows nothing once the station does") { it.streamTitle == null }
                    equal(listOf("/$file" to 0L, "/$file" to 0L), server.requests.toList())
                    // As much was heard as the position says, so nothing was thrown away to catch up.
                    check(samples.bytes >= 4500 * 44_100 * 2 / 1000) { "Only ${samples.bytes} bytes were played" }
                }
                instrumentation.onMain { stream.player.pause() }
                SystemClock.sleep(300)
                val position = instrumentation.onMain { stream.player.positionMs }
                SystemClock.sleep(300)
                equal(position, instrumentation.onMain { stream.player.positionMs })
            }
        }
        val short = wav(1)
        station(context.asset("station.mp3"), "After a recording").use { live ->
            AudioServer { _, from, _, output -> output.respond(short, from) }.use { server ->
                Streaming().use { stream ->
                    stream.play("${server.url}/first.wav")
                    instrumentation.onMain {
                        val url = "${live.url}/station.mp3"
                        stream.player.add(listOf(AudioItem("live", url, "live", "", "", "", null, null, Uri.parse(url))), 1)
                    }
                    stream.eventually("a station after a recording shows its title") { it.streamTitle == "After a recording" }
                }
            }
        }
        AudioServer { _, _, request, output ->
            if (request > 1) output.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
            else {
                output.write("HTTP/1.1 200 OK\r\nicy-name: Contract\r\nConnection: close\r\n\r\n".toByteArray())
                repeat(2) { output.write(context.asset("station.mp3")) }
            }
        }.use { server ->
            Streaming().use { stream ->
                stream.play("${server.url}/closed")
                stream.eventually("a station which has gone is an error") { it.failure?.retryable == true }
                equal(5, server.requests.size)
            }
        }
    }

    private fun speed() {
        AudioServer { _, from, _, output -> output.respond(wav, from) }.use { server ->
            Streaming().use { stream ->
                instrumentation.onMain { stream.player.setSpeed(2f) }
                stream.play("${server.url}/fast.wav")
                stream.eventually("starts") { it.playing && it.positionMs > 0 }
                val started = SystemClock.elapsedRealtime()
                val first = instrumentation.onMain { stream.player.positionMs }
                var last = first
                repeat(15) {
                    SystemClock.sleep(100)
                    val position = instrumentation.onMain { stream.player.positionMs }
                    check(position >= last) { "The position went back from $last to $position" }
                    last = position
                }
                val rate = (last - first).toDouble() / (SystemClock.elapsedRealtime() - started)
                // An idle emulator plays slower than the clock, so this only rules out normal speed.
                check(rate in 1.3..2.4) { "Media time passed at $rate times the clock" }
                stream.finish("ends")
                equal(6000L, instrumentation.onMain { stream.player.positionMs })
            }
        }
    }

    private fun ended() {
        val short = wav(1)
        AudioServer { _, from, _, output -> output.respond(short, from) }.use { server ->
            Streaming().use { stream ->
                val manager = context.getSystemService(AudioManager::class.java)
                fun listed() = manager.activePlaybackConfigurations.any { it.audioAttributes.usage == AudioAttributes.USAGE_MEDIA }
                stream.play("${server.url}/first.wav")
                stream.finish("ends")
                val deadline = SystemClock.elapsedRealtime() + 3000
                while (listed()) {
                    check(SystemClock.elapsedRealtime() < deadline) { "An ended player is still listed as playing" }
                    SystemClock.sleep(50)
                }
                TrackSamples().use { samples ->
                    val url = "${server.url}/second.wav"
                    instrumentation.onMain {
                        stream.player.add(listOf(AudioItem("second", url, "second", "", "", "", null, null, Uri.parse(url))), 1)
                        stream.player.setRepeat(AudioRepeat.QUEUE)
                        stream.player.setShuffle(true)
                    }
                    SystemClock.sleep(1000)
                    equal(0, samples.bytes)
                    instrumentation.onMain { equal(AudioState.ENDED, stream.player.state) }
                }
            }
        }
    }

    private fun seekClock() {
        val long = wav(20)
        AudioServer { _, from, _, output -> output.respond(long, from) }.use { server ->
            Streaming().use { stream ->
                stream.play("${server.url}/seek.wav")
                stream.eventually("plays") { it.playing && it.positionMs > 300 }
                instrumentation.onMain { stream.player.seekTo(5000) }
                stream.eventually("plays from the position") { it.playing && it.positionMs > 5200 }
                val positions = (0 until 25).map {
                    SystemClock.sleep(40)
                    instrumentation.onMain { stream.player.positionMs }
                }
                equal(positions.sorted(), positions)
                check(positions.distinct().size >= 18) { "The position moved in steps: $positions" }
            }
        }
    }

    private fun rates() {
        val short = wav(2)
        AudioServer { path, from, _, output ->
            output.respond(if (path.endsWith("wav")) short else context.asset("tone.flac"), from)
        }.use { server ->
            Streaming().use { stream ->
                val urls = listOf("${server.url}/one.wav", "${server.url}/two.flac")
                TrackSamples().use { samples ->
                    instrumentation.onMain {
                        stream.player.setQueue(urls.map { AudioItem(it, it, it, "", "", "", null, null, Uri.parse(it)) }, 0, 0)
                        stream.player.setSpeed(1.5f)
                        stream.player.prepare()
                        stream.player.play()
                    }
                    stream.finish("both end")
                    equal(short.size - 44 + 2 * 44_100, samples.bytes)
                }
                instrumentation.onMain { equal(1, stream.player.index) }
            }
        }
    }

    private fun stall() {
        // Android reads about 128 KB to recognise a file, so more than that arrives before the stall.
        val long = wav(16)
        AudioServer { _, from, _, output ->
            output.respond(long, from, 192_000)
            SystemClock.sleep(6000)
            output.write(long, 192_000, long.size - 192_000)
            output.flush()
        }.use { server ->
            Streaming().use { stream ->
                TrackSamples().use { samples ->
                    instrumentation.onMain { stream.player.setSpeed(4f) }
                    stream.play("${server.url}/stall.wav")
                    stream.eventually("starts") { it.playing }
                    stream.eventually("buffers once it runs dry") { it.state == AudioState.BUFFERING }
                    stream.finish("ends after the stall")
                    equal(long.size - 44, samples.bytes)
                }
            }
        }
    }

    private fun cache() {
        // The app's cache outlives a run of these contracts.
        val run = System.nanoTime()
        AudioServer { _, from, _, output -> output.respond(wav, from) }.use { server ->
            fun play(path: String, id: String) = Streaming(cache = true).use { stream ->
                TrackSamples().use { samples ->
                    stream.play("${server.url}/$path", id)
                    stream.finish("$path ends")
                    equal("$path: ${wav.size - 44}", "$path: ${samples.bytes}")
                }
            }
            play("first.wav", "episode-$run")
            // The same item is served from storage, whatever its address is now.
            play("signed-again.wav", "episode-$run")
            equal(listOf("/first.wav" to 0L), server.requests.toList())
            play("first.wav", "another-$run")
            equal(2, server.requests.size)

            val directory = File(context.cacheDir, "audio-cache-contract")
            directory.deleteRecursively()
            fun read(key: String) = AudioStreamSource(AudioCache(directory, 120_000).opener(key, httpOpener("${server.url}/$key"))).use { source ->
                val bytes = ByteArray(wav.size)
                var count = 0
                while (count < bytes.size) {
                    val read = source.readAt(count.toLong(), bytes, count, bytes.size - count)
                    check(read > 0) { "$key ended at $count" }
                    count += read
                }
                check(bytes.contentEquals(wav)) { "$key was read back changed" }
            }
            val before = server.requests.size
            read("kept")
            // A cache opened again over the same files still has it.
            read("kept")
            equal(before + 1, server.requests.size)
            read("evicting")
            val size = directory.listFiles().orEmpty().sumOf { it.length() }
            check(size in 1..120_000L) { "The cache holds $size bytes" }
            directory.deleteRecursively()
        }
    }

    private fun dash() {
        AudioServer { path, from, _, output ->
            val body = try {
                context.asset(path.removePrefix("/"))
            } catch (error: IOException) {
                return@AudioServer
            }
            output.respond(body, from)
        }.use { server ->
            Streaming().use { stream ->
                TrackSamples().use { samples ->
                    stream.play("${server.url}/dash/manifest.mpd")
                    stream.eventually("duration from the manifest") { it.durationMs == 4000L }
                    stream.finish("DASH ends")
                    // Four seconds of 48 kHz mono, give or take the encoder's last frame.
                    check(samples.bytes in 4 * 48_000 * 2..4 * 48_000 * 2 + 2048) { "DASH wrote ${samples.bytes} bytes" }
                }
                check(server.requests.map { it.first }.distinct().size == 7) { "Requests: ${server.requests}" }
            }
        }
    }

    private fun representations() {
        val manifest = String(context.asset("dash/manifest.mpd"))
        val playable = manifest.substringAfter("<Representation").substringBefore("</Representation>")
        fun other(id: Int, codecs: String, bandwidth: Int) = "<Representation" + playable.replace("id=\"0\"", "id=\"$id\"")
            .replace("mp4a.40.2", codecs).replace("32000", bandwidth.toString()) + "</Representation>"
        val beside = manifest.replace("</AdaptationSet>", other(1, "mp4a.40.2", 16_000) + other(2, "dtsx", 900_000) + "</AdaptationSet>")
        val before = manifest.replaceFirst("<AdaptationSet", "<AdaptationSet contentType=\"audio\">" + other(3, "dtsx", 900_000) + "</AdaptationSet><AdaptationSet")
        val none = manifest.replace("mp4a.40.2", "dtsx")
        check(listOf(beside, before, none).none { it == manifest })
        AudioServer { path, from, _, output ->
            output.respond(when (path) {
                "/dash/beside.mpd" -> beside.toByteArray()
                "/dash/before.mpd" -> before.toByteArray()
                "/dash/none.mpd" -> none.toByteArray()
                else -> try { context.asset(path.removePrefix("/")) } catch (error: IOException) { return@AudioServer }
            }, from)
        }.use { server ->
            for (name in listOf("beside", "before")) Streaming().use { stream ->
                val asked = server.requests.size
                instrumentation.onMain { stream.player.setSpeed(4f) }
                stream.play("${server.url}/dash/$name.mpd")
                stream.finish("$name ends")
                val segments = server.requests.drop(asked + 1).map { it.first }
                check(segments.size == 6 && segments.all { "stream0" in it }) { "$name: $segments" }
            }
            Streaming().use { stream ->
                stream.play("${server.url}/dash/none.mpd")
                stream.eventually("nothing to decode is reported") { it.failure?.kind == "unsupported" }
            }
        }
    }

    private fun hostileManifests() {
        fun manifest(content: String, duration: String = "PT4S", id: String = "0") = "<MPD type=\"static\" mediaPresentationDuration=\"$duration\"><Period>" +
            "<AdaptationSet contentType=\"audio\"><Representation id=\"$id\" codecs=\"mp4a.40.2\">$content</Representation></AdaptationSet></Period></MPD>"
        fun timeline(segment: String) = "<SegmentTemplate media=\"\$Number\$.m4s\"><SegmentTimeline>$segment</SegmentTimeline></SegmentTemplate>"
        val manifests = mapOf(
            "repeats" to manifest(timeline("<S d=\"1\" r=\"2000000000\"/>")),
            "fills" to manifest(timeline("<S d=\"1\" r=\"-1\"/>"), "PT2000000000S"),
            "stands" to manifest(timeline("<S d=\"0\" r=\"-1\"/>")),
            "divides" to manifest("<SegmentTemplate media=\"\$Number\$.m4s\" timescale=\"1000000\" duration=\"1\"/>", "PT9000S"),
            "pads" to manifest("<SegmentTemplate media=\"\$Number%02147483000d\$.m4s\" duration=\"1\"/>", "PT90000S"),
            "expands" to manifest("<SegmentTemplate media=\"${"\$RepresentationID\$".repeat(200)}\" duration=\"1\"/>", "PT90000S", "a".repeat(4000)),
            "nests" to manifest("<S>".repeat(400_000)),
            "crowds" to manifest("<S/>".repeat(400_000)),
        )
        AudioServer { path, from, _, output ->
            manifests[path.removePrefix("/").removeSuffix(".mpd")]?.let { output.respond(it.toByteArray(), from) }
                ?: output.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
        }.use { server ->
            for (name in manifests.keys) Streaming().use { stream ->
                stream.play("${server.url}/$name.mpd")
                stream.eventually("$name is reported") { it.failure != null }
                // The padding is no part of the format, so that address is only one which does not exist.
                equal("$name: ${if (name == "pads") "source" else "unsupported"}", "$name: ${instrumentation.onMain { stream.player.failure?.kind }}")
            }
        }
    }

    private fun absurdGap() {
        val tone = context.asset("tone.m4a")
        fun box(type: String, content: ByteArray) = ByteBuffer.allocate(8 + content.size).putInt(8 + content.size).put(type.toByteArray()).put(content).array()
        fun find(type: String) = String(tone, Charsets.ISO_8859_1).indexOf(type) - 4
        // An iTunes tag for a gap at the end which is longer than the file.
        val gap = " 00000000 00000400 3FFFFFFF 000000000000AC44"
        val padded = tone + box("udta", box("meta", ByteArray(4) + box("hdlr", ByteArray(8) + "mdirappl".toByteArray() + ByteArray(9)) +
            box("ilst", box("----", box("mean", ByteArray(4) + "com.apple.iTunes".toByteArray()) + box("name", ByteArray(4) + "iTunSMPB".toByteArray()) +
                box("data", byteArrayOf(0, 0, 0, 1, 0, 0, 0, 0) + gap.toByteArray())))))
        // Without its edit list, which would come first.
        ByteBuffer.wrap(padded).putInt(find("moov"), padded.size - find("moov"))
        "free".toByteArray().copyInto(padded, find("edts") + 4)
        AudioServer { _, from, _, output -> output.respond(padded, from) }.use { server ->
            Streaming().use { stream ->
                TrackSamples().use { samples ->
                    stream.play("${server.url}/padded.m4a")
                    stream.finish("the padded file ends")
                    // Within the padding of a tone of one second.
                    check(abs(samples.bytes - 2 * 44_100) <= 2 * 2048) { "The padded file wrote ${samples.bytes} bytes" }
                }
            }
        }
    }

    /** Whether the system lists the player's wake lock. */
    private fun held() = ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand("dumpsys power"))
        .bufferedReader().use { Regex("PARTIAL_WAKE_LOCK +'ink:audio'").containsMatchIn(it.readText()) }

    private fun awake() {
        val long = wav(16)
        val answer = CountDownLatch(1)
        val rest = CountDownLatch(1)
        AudioServer { path, from, _, output ->
            when (path) {
                "/stall.wav" -> {
                    answer.await()
                    output.respond(long, from, 192_000)
                    rest.await()
                    output.write(long, 192_000, long.size - 192_000)
                }
                "/missing.wav" -> output.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                // Never answers.
                else -> Thread.sleep(20_000)
            }
        }.use { server ->
            fun expect(expected: Boolean, during: String) {
                val deadline = SystemClock.elapsedRealtime() + 2000
                while (held() != expected) check(SystemClock.elapsedRealtime() < deadline) {
                    if (expected) "The phone may sleep $during" else "The phone is kept awake $during"
                }
            }
            Streaming().use { stream ->
                fun tell(action: AudioPlayer.() -> Unit) = instrumentation.onMain { stream.player.action() }
                expect(false, "before anything loads")
                tell { setSpeed(4f) }
                stream.play("${server.url}/stall.wav")
                expect(true, "while the stream is opened")
                tell { pause() }
                expect(false, "while a loading player is paused")
                tell { play() }
                expect(true, "once it may play again")
                answer.countDown()
                stream.eventually("plays") { it.playing }
                expect(false, "while the track plays")
                stream.eventually("runs dry") { it.state == AudioState.BUFFERING }
                expect(true, "while the stream stalls")
                whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) { expect(false, "while another app has the sound") }
                expect(true, "after the other app's sound")
                rest.countDown()
                stream.eventually("plays on") { it.playing }
                expect(false, "while the track plays on")
                tell { pause() }
                expect(false, "while playback is paused")
                tell { play() }
                stream.finish("ends")
                expect(false, "after the end")

                stream.play("${server.url}/missing.wav", "missing")
                expect(true, "between retries")
                stream.eventually("fails") { it.failure != null }
                expect(false, "after a failure")

                stream.play("${server.url}/silent.wav", "silent")
                expect(true, "while a server says nothing")
                tell { stop() }
                expect(false, "after a stop")
                tell { play() }
                expect(true, "while it is asked again")
            }
            expect(false, "after the player was released")
        }
    }

    private fun focusAgain() {
        AudioHarness(instrumentation, "focus-again-contract", detached = true).use { audio ->
            val controller = audio.controller()
            audio.setQueue(item("a"))
            audio.execute("play")
            audio.status("playing")
            val ways = mapOf<String, () -> Unit>(
                "play" to { audio.execute("play") },
                "toggle" to { audio.execute("toggle") },
                "a headset" to { controller.dispatchMediaButtonEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_HEADSETHOOK)) },
            )
            for ((name, press) in ways) whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) {
                audio.eventually("$name: paused by the other sound") { it.getString("status") == "paused" && it.getBoolean("playWhenReady") }
                audio.eventually("$name: a play button is offered") {
                    controller.playbackState?.let { state -> state.actions and PlaybackState.ACTION_PLAY != 0L && state.actions and PlaybackState.ACTION_PAUSE == 0L } == true
                }
                press()
                audio.status("playing", "$name plays again")
            }
            // A pause still outlasts the other sound.
            whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) {
                audio.status("paused")
                audio.execute("pause")
            }
            SystemClock.sleep(300)
            equal("paused", audio.state().getString("status"))
        }
    }

    private fun fileTags() {
        AudioHarness(instrumentation, "tags-contract", detached = true).use { audio ->
            val controller = audio.controller()
            fun shows(title: String, artist: String) = audio.eventually("shows $title by $artist") {
                val metadata = controller.metadata
                metadata?.getString("android.media.metadata.TITLE") == title &&
                    metadata.getString("android.media.metadata.ARTIST") == artist
            }
            audio.setQueue(item("a", "tagged.mp3").put("title", ""))
            audio.execute("prepare")
            shows("Tagged Title", "Tagged Artist")
            audio.setQueue(item("b", "tagged.mp3").put("title", "Given"))
            audio.execute("prepare")
            shows("Given", "Tagged Artist")
        }
    }

    /** Takes focus as another app would, for [action]. */
    private fun whileAnotherTakes(gain: Int, action: () -> Unit) {
        val manager = context.getSystemService(AudioManager::class.java)
        val request = AudioFocusRequest.Builder(gain)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).build())
            .setOnAudioFocusChangeListener {}
            .build()
        equal(AudioManager.AUDIOFOCUS_REQUEST_GRANTED, manager.requestAudioFocus(request))
        try {
            action()
        } finally {
            manager.abandonAudioFocusRequest(request)
        }
    }

    private fun focus() {
        AudioHarness(instrumentation, "focus-contract").use { audio ->
            audio.setQueue(item("a"))
            audio.execute("play")
            fun playing(description: String) = audio.eventually(description) { it.getString("status") == "playing" }
            fun advances() {
                val from = audio.state().getLong("positionMs")
                audio.eventually("keeps advancing") { it.getLong("positionMs") > from + 200 }
            }
            fun halts(description: String) {
                audio.eventually(description) { it.getString("status") != "playing" }
                SystemClock.sleep(200)
                val at = audio.state().getLong("positionMs")
                SystemClock.sleep(300)
                equal(at, audio.state().getLong("positionMs"))
            }
            playing("starts")
            whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT) {
                halts("a short loss pauses")
                equal(true, audio.state().getBoolean("playWhenReady"))
            }
            playing("resumes after a short loss")
            // Music lowers its volume under a sound which allows that, and speech waits.
            whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK) { advances() }
            audio.execute("replace", JSONObject().put("id", "a").put("item", item("a").put("usage", "speech")))
            playing("plays speech")
            whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK) { halts("speech does not duck") }
            playing("speech resumes")
            whileAnotherTakes(AudioManager.AUDIOFOCUS_GAIN) {
                audio.eventually("a lasting loss pauses") { !it.getBoolean("playWhenReady") }
            }
            SystemClock.sleep(300)
            equal(false, audio.state().getBoolean("playWhenReady"))
        }
        alarmFocus()
    }

    /** Another app's sound stops for an alarm, and goes on once the alarm has paused or ended. */
    private fun alarmFocus() {
        val manager = context.getSystemService(AudioManager::class.java)
        val changes = LinkedBlockingQueue<Int>()
        val music = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
            .setOnAudioFocusChangeListener { changes.add(it) }
            .build()
        fun hears(change: Int) = equal(change, changes.poll(15, TimeUnit.SECONDS))
        val short = wav(1)
        AudioServer { _, from, _, output -> output.respond(short, from) }.use { server ->
            Streaming(usage = AudioUsage.ALARM).use { stream ->
                equal(AudioManager.AUDIOFOCUS_REQUEST_GRANTED, manager.requestAudioFocus(music))
                try {
                    stream.play("${server.url}/alarm.wav")
                    hears(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT)
                    instrumentation.onMain { stream.player.pause() }
                    hears(AudioManager.AUDIOFOCUS_GAIN)
                    instrumentation.onMain { stream.player.play() }
                    hears(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT)
                    stream.finish("the alarm ends")
                    hears(AudioManager.AUDIOFOCUS_GAIN)
                } finally {
                    manager.abandonAudioFocusRequest(music)
                }
            }
        }
    }
}
