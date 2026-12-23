package com.vandam.ink

import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.NotFoundException
import com.google.zxing.Reader
import com.google.zxing.Result
import com.google.zxing.aztec.AztecReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.BitArray
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.datamatrix.DataMatrixReader
import com.google.zxing.oned.CodaBarReader
import com.google.zxing.oned.Code128Reader
import com.google.zxing.oned.Code39Reader
import com.google.zxing.oned.Code93Reader
import com.google.zxing.oned.EAN13Reader
import com.google.zxing.oned.EAN8Reader
import com.google.zxing.oned.ITFReader
import com.google.zxing.oned.OneDReader
import com.google.zxing.oned.UPCAReader
import com.google.zxing.oned.UPCEReader
import com.google.zxing.pdf417.PDF417Reader
import com.google.zxing.qrcode.QRCodeReader
import java.nio.ByteBuffer
import java.util.EnumMap

internal class InkCode(val text: String, val format: String, val rawBytes: ByteArray?)

/** Reads a code of one of [formats] from the luminance plane of a camera frame. */
internal class InkCodeDecoder(formats: List<String>) {
    private val asked = formats.map(FORMATS::getValue)
    private val hints = EnumMap<DecodeHintType, Any>(DecodeHintType::class.java).apply {
        put(DecodeHintType.POSSIBLE_FORMATS, asked)
        put(DecodeHintType.TRY_HARDER, true)
        put(DecodeHintType.ALSO_INVERTED, true)
        put(DecodeHintType.CHARACTER_SET, "UTF-8")
    }
    private val readers = readers()

    // Each format's own reader, in the order of ZXing's `MultiFormatReader`, which would keep them all. A build
    // leaves out the readers of the formats its app never names.
    private fun readers(): List<Reader> {
        for (format in FORMATS.entries) {
            check(format.value !in asked || included(format.key)) { "The ${format.key} format was left out of this app" }
        }
        val readers = mutableListOf<Reader>()
        if (BuildConfig.INK_CODE_QR && BarcodeFormat.QR_CODE in asked) readers.add(QRCodeReader())
        if (BuildConfig.INK_CODE_DATA_MATRIX && BarcodeFormat.DATA_MATRIX in asked) readers.add(DataMatrixReader())
        if (BuildConfig.INK_CODE_AZTEC && BarcodeFormat.AZTEC in asked) readers.add(AztecReader())
        if (BuildConfig.INK_CODE_PDF417 && BarcodeFormat.PDF_417 in asked) readers.add(PDF417Reader())
        val rows = mutableListOf<OneDReader>()
        // EAN-13 reads UPC-A too.
        if (BuildConfig.INK_CODE_EAN_13 && BarcodeFormat.EAN_13 in asked) rows.add(EAN13Reader())
        else if (BuildConfig.INK_CODE_UPC_A && BarcodeFormat.UPC_A in asked) rows.add(UPCAReader())
        if (BuildConfig.INK_CODE_EAN_8 && BarcodeFormat.EAN_8 in asked) rows.add(EAN8Reader())
        if (BuildConfig.INK_CODE_UPC_E && BarcodeFormat.UPC_E in asked) rows.add(UPCEReader())
        if (BuildConfig.INK_CODE_CODE_39 && BarcodeFormat.CODE_39 in asked) rows.add(Code39Reader())
        if (BuildConfig.INK_CODE_CODE_93 && BarcodeFormat.CODE_93 in asked) rows.add(Code93Reader())
        if (BuildConfig.INK_CODE_CODE_128 && BarcodeFormat.CODE_128 in asked) rows.add(Code128Reader())
        if (BuildConfig.INK_CODE_ITF && BarcodeFormat.ITF in asked) rows.add(ITFReader())
        if (BuildConfig.INK_CODE_CODABAR && BarcodeFormat.CODABAR in asked) rows.add(CodaBarReader())
        if (rows.isNotEmpty()) readers.add(RowReader(rows, BarcodeFormat.UPC_A in asked))
        return readers
    }

    private fun included(format: String): Boolean = when (format) {
        "qr" -> BuildConfig.INK_CODE_QR
        "aztec" -> BuildConfig.INK_CODE_AZTEC
        "data-matrix" -> BuildConfig.INK_CODE_DATA_MATRIX
        "pdf417" -> BuildConfig.INK_CODE_PDF417
        "codabar" -> BuildConfig.INK_CODE_CODABAR
        "code-39" -> BuildConfig.INK_CODE_CODE_39
        "code-93" -> BuildConfig.INK_CODE_CODE_93
        "code-128" -> BuildConfig.INK_CODE_CODE_128
        "ean-8" -> BuildConfig.INK_CODE_EAN_8
        "ean-13" -> BuildConfig.INK_CODE_EAN_13
        "itf" -> BuildConfig.INK_CODE_ITF
        "upc-a" -> BuildConfig.INK_CODE_UPC_A
        "upc-e" -> BuildConfig.INK_CODE_UPC_E
        else -> false
    }

    /** One pass over a row for every linear format, as ZXing's `MultiFormatOneDReader` makes. */
    private class RowReader(private val readers: List<OneDReader>, private val upcA: Boolean) : OneDReader() {
        override fun decodeRow(rowNumber: Int, row: BitArray, hints: Map<DecodeHintType, *>?): Result {
            for (reader in readers) {
                val result = try {
                    reader.decodeRow(rowNumber, row, hints)
                } catch (_: ReaderException) {
                    continue
                }
                // A UPC-A code is an EAN-13 code which starts with 0.
                if (!upcA || result.barcodeFormat != BarcodeFormat.EAN_13 || result.text[0] != '0') return result
                return Result(result.text.substring(1), result.rawBytes, result.resultPoints, BarcodeFormat.UPC_A)
                    .apply { putAllMetadata(result.resultMetadata) }
            }
            throw NotFoundException.getNotFoundInstance()
        }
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
        val image = BinaryBitmap(HybridBinarizer(PlanarYUVLuminanceSource(data, width, height, 0, 0, width, height, false)))
        val result = try {
            read(image) ?: run {
                image.blackMatrix.flip()
                read(image)
            }
        } catch (_: ReaderException) {
            null
        } ?: return null
        val format = FORMATS.entries.firstOrNull { it.value == result.barcodeFormat }?.key
            ?: error("Scanner returned an unsupported code format")
        return InkCode(result.text, format, result.rawBytes)
    }

    private fun read(image: BinaryBitmap): Result? {
        for (reader in readers) {
            try {
                return reader.decode(image, hints)
            } catch (_: ReaderException) {
                continue
            } finally {
                reader.reset()
            }
        }
        return null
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
