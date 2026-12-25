package com.vandam.ink

import android.media.MediaCodecList
import android.util.Xml
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.URL
import org.xmlpull.v1.XmlPullParser

/** A part of a resource: all of [url], or the bytes [range] of it. */
internal data class DashPart(val url: String, val range: LongRange? = null, val startUs: Long = 0)

/** The audio representation of a static manifest. Without [parts] it is the single file [url]. */
internal class DashAudio(
    val url: String,
    val initialisation: DashPart?,
    val parts: List<DashPart>,
    val durationUs: Long,
    /** The media time of the first sample of the presentation. */
    val offsetUs: Long,
)

/** The most elements and segments of a manifest: a day of one-second segments has 86,400. */
private const val MAX_PARTS = 100_000
private const val MAX_DEPTH = 32
private const val MAX_TEMPLATE = 4096
/** The most characters in the addresses of all segments. */
private const val MAX_ADDRESSES = 32 * 1024 * 1024L

private fun unsupported(reason: String): Nothing = throw UnsupportedOperationException("Unsupported DASH manifest: $reason")

private class Node(val name: String, val attributes: Map<String, String>) {
    val children = mutableListOf<Node>()
    var text = ""
    fun all(name: String) = children.filter { it.name == name }
    fun one(name: String) = children.firstOrNull { it.name == name }
}

private fun tree(bytes: ByteArray): Node {
    val parser = Xml.newPullParser()
    parser.setInput(bytes.inputStream(), null)
    val stack = mutableListOf(Node("", emptyMap()))
    var count = 0
    while (true) {
        when (parser.next()) {
            XmlPullParser.END_DOCUMENT -> return stack.first()
            XmlPullParser.START_TAG -> {
                if (++count > MAX_PARTS || stack.size > MAX_DEPTH) unsupported("too many elements")
                val node = Node(parser.name.substringAfter(':'), (0 until parser.attributeCount)
                    .associate { parser.getAttributeName(it) to parser.getAttributeValue(it) })
                stack.last().children += node
                stack += node
            }
            XmlPullParser.TEXT -> stack.last().let { if (it.text.length < MAX_TEMPLATE) it.text += parser.text }
            XmlPullParser.END_TAG -> stack.removeAt(stack.lastIndex)
        }
    }
}

private val DURATION = Regex("P(?:(\\d+)D)?(?:T(?:(\\d+)H)?(?:(\\d+)M)?(?:([\\d.]+)S)?)?")

private fun durationUs(value: String?): Long {
    val (days, hours, minutes, seconds) = DURATION.matchEntire(value ?: return 0)?.destructured ?: return 0
    val whole = (days.toLongOrNull() ?: 0) * 86_400 + (hours.toLongOrNull() ?: 0) * 3600 + (minutes.toLongOrNull() ?: 0) * 60
    return whole * 1_000_000 + ((seconds.toDoubleOrNull() ?: 0.0) * 1_000_000).toLong()
}

private fun byteRange(value: String?): LongRange? = value?.split('-')?.let { it[0].toLong()..it[1].toLong() }

private val TEMPLATE = Regex("\\$(RepresentationID|Number|Time|Bandwidth|)(%0(\\d{1,2})d)?\\$")

private fun fill(template: String, id: String, bandwidth: Long, number: Long, time: Long): String {
    if (template.length > MAX_TEMPLATE || id.length > MAX_TEMPLATE) unsupported("a long address")
    return TEMPLATE.replace(template) {
        val value = when (it.groupValues[1]) {
            "RepresentationID" -> id
            "Number" -> number.toString()
            "Time" -> time.toString()
            "Bandwidth" -> bandwidth.toString()
            else -> "$"
        }
        value.padStart(it.groupValues[3].toIntOrNull() ?: 0, '0')
    }
}

private fun limit(count: Int, address: String) {
    if (address.length.toLong() * count > MAX_ADDRESSES) unsupported("long addresses")
}

/** Whether the device can decode [codec], written as in RFC 6381. */
private fun decodes(codec: String): Boolean {
    val name = codec.lowercase()
    val type = "audio/" + when (val kind = name.substringBefore('.')) {
        "mp4a" -> when (name.split('.').getOrNull(1)) {
            "69", "6b" -> "mpeg"
            "a5" -> "ac3"
            "a6" -> "eac3"
            else -> "mp4a-latm"
        }
        "mp3" -> "mpeg"
        "ac-3" -> "ac3"
        "ec-3" -> "eac3"
        else -> kind
    }
    return MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.any { info ->
        !info.isEncoder && info.supportedTypes.any { it.equals(type, true) }
    }
}

internal fun parseDash(url: String, bytes: ByteArray): DashAudio {
    val mpd = tree(bytes).one("MPD") ?: unsupported("no MPD element")
    if (mpd.attributes["type"] == "dynamic") unsupported("live streams")
    val periods = mpd.all("Period")
    val period = periods.singleOrNull() ?: unsupported("${periods.size} periods")
    val durationUs = durationUs(period.attributes["duration"] ?: mpd.attributes["mediaPresentationDuration"])
    fun isAudio(set: Node) = (set.attributes["contentType"] ?: set.attributes["mimeType"]
        ?: set.one("Representation")?.attributes?.get("mimeType")).orEmpty().startsWith("audio")
    val sets = period.all("AdaptationSet").filter(::isAudio)
    val main = sets.firstOrNull { node -> node.all("Role").any { it.attributes["value"] == "main" } }
        ?: sets.firstOrNull() ?: unsupported("no audio")
    // Another codec has its own set, preferably in the same language.
    val (set, representation) = (listOf(main) + (sets - main).sortedBy { it.attributes["lang"] != main.attributes["lang"] })
        .firstNotNullOfOrNull { set ->
            set.all("Representation")
                .filter { (it.attributes["codecs"] ?: set.attributes["codecs"])?.let(::decodes) != false }
                .maxByOrNull { it.attributes["bandwidth"]?.toLongOrNull() ?: 0 }?.let { set to it }
        } ?: unsupported("no audio which this device can decode")
    val levels = listOf(mpd, period, set, representation)
    if (levels.any { it.one("ContentProtection") != null }) unsupported("protected content")
    var base = URL(url)
    for (level in levels) level.one("BaseURL")?.let { base = URL(base, it.text.trim()) }
    val id = representation.attributes["id"].orEmpty()
    val bandwidth = representation.attributes["bandwidth"]?.toLongOrNull() ?: 0
    // Inner levels replace the attributes and lists of outer ones.
    fun inherited(element: String) = levels.drop(1).mapNotNull { it.one(element) }.takeIf { it.isNotEmpty() }?.let { found ->
        Node(element, found.fold(emptyMap()) { all, node -> all + node.attributes }).also { merged ->
            merged.children += found.reversed().flatMap { it.children }.groupBy { it.name }.flatMap { (name, nodes) ->
                if (name == "SegmentURL") nodes else listOf(nodes.first())
            }
        }
    }
    val template = inherited("SegmentTemplate")
    val list = inherited("SegmentList")
    val info = template ?: list
    val timescale = info?.attributes?.get("timescale")?.toLong() ?: 1
    if (timescale <= 0) unsupported("a timescale of $timescale")
    fun us(units: Long) = (units * 1_000_000.0 / timescale).toLong()
    val offset = info?.attributes?.get("presentationTimeOffset")?.toLong() ?: 0
    val number = info?.attributes?.get("startNumber")?.toLong() ?: 1
    val step = info?.attributes?.get("duration")?.toLong()
    val timeline = info?.one("SegmentTimeline")?.let { node ->
        val times = mutableListOf<Long>()
        var time = 0L
        val entries = node.all("S")
        for ((index, entry) in entries.withIndex()) {
            time = entry.attributes["t"]?.toLong() ?: time
            val length = entry.attributes["d"]?.toLong()?.takeIf { it > 0 } ?: unsupported("a segment without a duration")
            var repeat = entry.attributes["r"]?.toLong() ?: 0
            if (repeat < 0) {
                val end = entries.getOrNull(index + 1)?.attributes?.get("t")?.toLong()
                    ?: (offset + durationUs * timescale / 1_000_000)
                repeat = (end - time + length - 1) / length - 1
            }
            if (repeat >= MAX_PARTS - times.size) unsupported("too many segments")
            for (i in 0..repeat) {
                times += time
                time += length
            }
        }
        times
    }
    if (template != null) {
        val media = template.attributes["media"] ?: unsupported("a template without media")
        val times = timeline ?: run {
            val length = step?.takeIf { it > 0 } ?: unsupported("a template without segment durations")
            val count = (durationUs * timescale / 1_000_000 + length - 1) / length
            if (count <= 0) unsupported("no duration")
            if (count > MAX_PARTS) unsupported("too many segments")
            List(count.toInt()) { offset + it * length }
        }
        fun address(index: Int) = URL(base, fill(media, id, bandwidth, number + index, times[index])).toString()
        if (times.isNotEmpty()) limit(times.size, address(0))
        val parts = times.mapIndexed { index, time -> DashPart(address(index), startUs = us(time - offset)) }
        val initialisation = template.attributes["initialization"]
            ?.let { DashPart(URL(base, fill(it, id, bandwidth, number, 0)).toString()) }
            ?: template.one("Initialization")?.let {
                DashPart(URL(base, it.attributes["sourceURL"] ?: "").toString(), byteRange(it.attributes["range"]))
            }
        return DashAudio(url, initialisation, parts, durationUs, us(offset))
    }
    if (list != null) {
        val initialisation = list.one("Initialization")?.let {
            DashPart(URL(base, it.attributes["sourceURL"] ?: "").toString(), byteRange(it.attributes["range"]))
        }
        val segments = list.all("SegmentURL")
        limit(segments.size, base.toString())
        val parts = segments.mapIndexed { index, segment ->
            val start = timeline?.getOrNull(index)?.let { it - offset } ?: (index * (step ?: 0))
            DashPart(URL(base, segment.attributes["media"] ?: "").toString(), byteRange(segment.attributes["mediaRange"]), us(start))
        }
        return DashAudio(url, initialisation, parts, durationUs, us(offset))
    }
    return DashAudio(base.toString(), null, emptyList(), durationUs, us(offset))
}

/** [part] of a resource read through [base], which opens the whole of its URL. */
private fun partOpener(part: DashPart, base: AudioOpener): AudioOpener {
    val range = part.range ?: return base
    val length = range.last - range.first + 1
    return AudioOpener { position, cancelled ->
        val opened = base.open(range.first + position, cancelled)
        var remaining = length - position
        val input = object : InputStream() {
            override fun read() = throw UnsupportedOperationException()
            override fun read(buffer: ByteArray, offset: Int, count: Int): Int {
                if (remaining <= 0) return -1
                val read = opened.input.read(buffer, offset, minOf(count.toLong(), remaining).toInt())
                if (read > 0) remaining -= read
                return read
            }
        }
        OpenedAudio(input, length) { opened.close() }
    }
}

/** The parts as one resource, one after another. Positions are found by the sizes read so far. */
internal fun joinedOpener(parts: List<DashPart>, open: (DashPart) -> AudioOpener): AudioOpener {
    val sizes = mutableMapOf<Int, Long>()
    return AudioOpener { position, cancelled ->
        var index = 0
        var start = 0L
        while (index < parts.size && sizes[index]?.let { start + it <= position } == true) start += sizes.getValue(index++)
        var current: OpenedAudio? = null
        var skip = position - start
        val input = object : InputStream() {
            private var read = 0L
            override fun read() = throw UnsupportedOperationException()
            override fun read(buffer: ByteArray, offset: Int, count: Int): Int {
                while (index < parts.size) {
                    val opened = current ?: partOpener(parts[index], open(parts[index])).open(skip, cancelled).also {
                        current = it
                        read = skip
                        skip = 0
                    }
                    val result = opened.input.read(buffer, offset, count)
                    if (result >= 0) {
                        read += result
                        return result
                    }
                    if (opened.total?.let { read < it } == true) throw java.io.IOException("Audio stream ended early")
                    sizes[index++] = read
                    opened.close()
                    current = null
                }
                return -1
            }
        }
        OpenedAudio(input, null) { current?.close() }
    }
}

internal fun readManifest(source: AudioStreamSource): ByteArray {
    val bytes = ByteArrayOutputStream()
    val buffer = ByteArray(64 * 1024)
    while (bytes.size() < 8 * 1024 * 1024) {
        val read = source.readAt(bytes.size().toLong(), buffer, 0, buffer.size)
        if (read < 0) return bytes.toByteArray()
        bytes.write(buffer, 0, read)
    }
    throw UnsupportedOperationException("DASH manifest is too large")
}
