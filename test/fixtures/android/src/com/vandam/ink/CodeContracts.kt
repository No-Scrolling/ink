package com.vandam.ink

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import org.json.JSONObject
import java.nio.ByteBuffer
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * `assets/codes` holds codes which zxing-cpp wrote. `assets/barcodes` holds the pictures the barcode adapter made
 * when it wrote through ZXing's `MultiFormatWriter`, each of which zxing-cpp reads back.
 */
internal class CodeContracts(private val instrumentation: Instrumentation) {
    private class Case(val format: String, val value: String, val read: String = value)

    // What a reader reports follows each symbology: Codabar drops its start and stop letters.
    private val cases = listOf(
        Case("qr", "Ink pass €42"), Case("aztec", "Ink aztec 42"), Case("data-matrix", "Ink data matrix 42"),
        Case("pdf417", "Ink pdf417 42"), Case("codabar", "A40156B", "40156"), Case("code-39", "INK-39"),
        Case("code-93", "INK-93"), Case("code-128", "Ink-128"), Case("ean-8", "96385074"),
        Case("ean-13", "4006381333931"), Case("itf", "00012345678905"), Case("upc-a", "036000291452"),
        Case("upc-e", "01234565"),
    )

    fun run(test: (String, () -> Unit) -> Unit) {
        test("the scanner reads every format from camera planes, upright, turned and matrix codes inverted", ::scans)
        test("barcodes of every format keep their pixels", ::pictures)
    }

    private fun picture(path: String): Bitmap =
        instrumentation.context.assets.open(path).use(BitmapFactory::decodeStream)

    private fun scans() {
        val every = cases.map { it.format }
        for (case in cases) {
            val bitmap = picture("codes/${case.format}.png")
            val w = bitmap.width
            val h = bitmap.height
            val grey = ByteArray(w * h) { bitmap.getPixel(it % w, it / w).toByte() }
            val turned = ByteArray(w * h)
            for (y in 0 until h) for (x in 0 until w) turned[x * h + h - 1 - y] = grey[y * w + x]
            val inverted = ByteArray(w * h) { (255 - (grey[it].toInt() and 0xff)).toByte() }
            for ((name, data, width) in listOf(Triple("upright", grey, w), Triple("turned", turned, h), Triple("inverted", inverted, w))) {
                // ZXing inverts the matrix, which linear readers do not use.
                if (name == "inverted" && case.format !in listOf("qr", "aztec", "data-matrix", "pdf417")) continue
                for (formats in listOf(listOf(case.format), every)) {
                    val code = InkCodeDecoder(formats).scan(data, width)
                    // Alone, EAN-13 reads a UPC-A code with its leading zero.
                    check(code?.format == case.format && code.text == case.read) {
                        "${case.format} $name among ${formats.size}: ${code?.format} ${code?.text}"
                    }
                }
            }
        }
        val upcA = picture("codes/upc-a.png")
        val grey = ByteArray(upcA.width * upcA.height) { upcA.getPixel(it % upcA.width, it / upcA.width).toByte() }
        val code = InkCodeDecoder(listOf("ean-13")).scan(grey, upcA.width)
        check(code?.format == "ean-13" && code.text == "0036000291452") { "UPC-A as EAN-13: ${code?.format} ${code?.text}" }
        check(InkCodeDecoder(listOf("qr")).scan(grey, upcA.width) == null)
    }

    // A camera pads each row to its stride, but not the last one.
    private fun InkCodeDecoder.scan(data: ByteArray, width: Int): InkCode? {
        val height = data.size / width
        val stride = width + 37
        val plane = ByteBuffer.allocateDirect(stride * (height - 1) + width)
        for (row in 0 until height) {
            plane.position(row * stride)
            plane.put(data, row * width, width)
        }
        plane.rewind()
        return decode(plane, stride, width, height)
    }

    private fun pictures() {
        val activity = instrumentation.startActivitySync(
            Intent().setClassName(instrumentation.targetContext, Activity::class.java.name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        val adapter = createBarcodeAdapter(activity)!!
        try {
            for ((index, case) in cases.withIndex()) {
                val source = JSONObject().put("format", case.format).put("value", case.value).put("size", 300)
                val results = LinkedBlockingQueue<NativeResult>()
                adapter.execute(index.toLong(), "image", JSONObject().put("source", source.toString()).put("pixelSize", 360).toString()) { results.add(it) }
                val result = results.poll(10, TimeUnit.SECONDS)
                check(result is NativeResult.File) { "${case.format}: $result" }
                val made = java.io.File(result.path)
                val actual = BitmapFactory.decodeFile(result.path)
                check(actual.sameAs(picture("barcodes/${case.format}.png"))) { "${case.format} picture changed" }
                made.delete()
            }
        } finally {
            adapter.stop()
            activity.finish()
        }
    }
}
