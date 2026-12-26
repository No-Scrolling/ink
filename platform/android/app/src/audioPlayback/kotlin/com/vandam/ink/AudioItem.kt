package com.vandam.ink

import android.content.Context
import android.media.AudioAttributes
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject

internal const val SESSION_USAGE_EXTRA = "com.thelightphone.audio.USAGE"
internal const val AUDIO_SEEK_INCREMENT_MS = 15_000L

internal enum class AudioUsage(val value: String, val contentType: Int, val usage: Int = AudioAttributes.USAGE_MEDIA) {
    MUSIC("music", AudioAttributes.CONTENT_TYPE_MUSIC),
    SPEECH("speech", AudioAttributes.CONTENT_TYPE_SPEECH),
    /** For a whole player only. */
    ALARM("alarm", AudioAttributes.CONTENT_TYPE_SONIFICATION, AudioAttributes.USAGE_ALARM);

    fun attributes(): AudioAttributes =
        AudioAttributes.Builder().setUsage(usage).setContentType(contentType).build()

    companion object {
        fun from(value: String): AudioUsage = requireNotNull(entries.firstOrNull { it.value == value }) {
            "Audio usage must be music, speech or alarm"
        }
    }
}

internal data class AudioItem(
    val id: String,
    val src: String,
    val title: String,
    val artist: String,
    val album: String,
    val artwork: String,
    val duration: Long?,
    val usage: AudioUsage?,
    /** Where [src] plays from: a file, content, asset, HTTP(S) or media source address. */
    val uri: Uri,
) {
    fun json(): JSONObject = JSONObject()
        .put("id", id).put("src", src).put("title", title).put("artist", artist).put("album", album)
        .put("artwork", artwork).put("duration", duration).put("usage", usage?.value)

    companion object {
        fun from(value: JSONObject, resolve: (String) -> Uri): AudioItem {
            val src = value.getString("src")
            return AudioItem(
                id = value.getString("id").also { require(it.isNotBlank()) { "Audio item IDs must not be blank" } },
                src = src,
                title = value.getString("title"),
                artist = value.optString("artist"),
                album = value.optString("album"),
                artwork = value.optString("artwork"),
                duration = if (value.has("duration")) value.getDouble("duration").also {
                    require(it.isFinite() && it >= 0) { "Audio duration must be non-negative milliseconds" }
                }.toLong() else null,
                usage = if (value.has("usage")) AudioUsage.from(value.getString("usage")) else null,
                uri = resolve(src),
            )
        }

        fun list(values: JSONArray, resolve: (String) -> Uri): List<AudioItem> =
            List(values.length()) { from(values.getJSONObject(it), resolve) }
    }
}

internal fun audioItem(context: Context, bundle: InkBundle, value: JSONObject) =
    AudioItem.from(value) { audioSourceUri(context, it, bundle::audioUri) }
