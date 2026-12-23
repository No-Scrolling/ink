package com.vandam.ink

import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import java.nio.ByteBuffer
import java.util.EnumMap

internal class InkCode(val text: String, val format: String, val rawBytes: ByteArray?)

/** Reads a code of one of [formats] from the luminance plane of a camera frame. */
internal class InkCodeDecoder(formats: List<String>) {
    private val reader = MultiFormatReader().apply {
        setHints(
            EnumMap<DecodeHintType, Any>(DecodeHintType::class.java).apply {
                put(DecodeHintType.POSSIBLE_FORMATS, formats.map(FORMATS::getValue))
                put(DecodeHintType.TRY_HARDER, true)
                put(DecodeHintType.ALSO_INVERTED, true)
                put(DecodeHintType.CHARACTER_SET, "UTF-8")
            },
        )
    }

    fun decode(plane: ByteBuffer, rowStride: Int, width: Int, height: Int): InkCode? {
        val bytes = ByteArray(width * height)
        val rows = plane.duplicate()
        val start = rows.position()
        for (row in 0 until height) {
            rows.position(start + row * rowStride)
            rows.get(bytes, row * width, width)
        }
        attempt(bytes, width, height)?.let { return it }
        // ZXing reverses scan lines itself, but camera YUV sources cannot rotate.
        val rotated = ByteArray(bytes.size)
        for (y in 0 until height) {
            for (x in 0 until width) {
                rotated[(width - x - 1) * height + y] = bytes[y * width + x]
            }
        }
        return attempt(rotated, height, width)
    }

    private fun attempt(data: ByteArray, width: Int, height: Int): InkCode? {
        val source = PlanarYUVLuminanceSource(data, width, height, 0, 0, width, height, false)
        return try {
            val result = reader.decodeWithState(BinaryBitmap(HybridBinarizer(source)))
            val format = FORMATS.entries.firstOrNull { it.value == result.barcodeFormat }?.key
                ?: error("Scanner returned an unsupported code format")
            InkCode(result.text, format, result.rawBytes)
        } catch (_: ReaderException) {
            null
        } finally {
            reader.reset()
        }
    }

    private companion object {
        private val FORMATS = mapOf(
            "qr" to BarcodeFormat.QR_CODE,
            "aztec" to BarcodeFormat.AZTEC,
            "data-matrix" to BarcodeFormat.DATA_MATRIX,
            "pdf417" to BarcodeFormat.PDF_417,
            "codabar" to BarcodeFormat.CODABAR,
            "code-39" to BarcodeFormat.CODE_39,
            "code-93" to BarcodeFormat.CODE_93,
            "code-128" to BarcodeFormat.CODE_128,
            "ean-8" to BarcodeFormat.EAN_8,
            "ean-13" to BarcodeFormat.EAN_13,
            "itf" to BarcodeFormat.ITF,
            "upc-a" to BarcodeFormat.UPC_A,
            "upc-e" to BarcodeFormat.UPC_E,
        )
    }
}
