package ink;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.ReaderException;
import com.google.zxing.Result;
import com.google.zxing.common.HybridBinarizer;
import java.util.EnumMap;
import java.util.EnumSet;
import java.util.Locale;
import org.teavm.jso.JSBody;
import org.teavm.jso.JSExport;
import org.teavm.jso.JSFunctor;
import org.teavm.jso.JSObject;
import org.teavm.jso.typedarrays.Uint8Array;

public final class BarcodeReader {
    @JSFunctor
    public interface Decoder extends JSObject {
        JSObject decode(Uint8Array pixels, int width, int height);
    }

    @JSExport
    public static Decoder createDecoder(String[] names) {
        var formats = EnumSet.noneOf(BarcodeFormat.class);
        for (String name : names) formats.add(BarcodeWriter.format(name));
        var hints = new EnumMap<DecodeHintType, Object>(DecodeHintType.class);
        hints.put(DecodeHintType.POSSIBLE_FORMATS, formats);
        hints.put(DecodeHintType.TRY_HARDER, true);
        hints.put(DecodeHintType.ALSO_INVERTED, true);
        hints.put(DecodeHintType.CHARACTER_SET, "UTF-8");
        var reader = new MultiFormatReader();
        reader.setHints(hints);
        return (pixels, width, height) -> {
            byte[] luminance = new byte[width * height];
            for (int i = 0; i < luminance.length; i++) luminance[i] = (byte) pixels.get(i);
            var decoded = attempt(reader, luminance, width, height);
            if (decoded == null) {
                // PlanarYUVLuminanceSource cannot rotate when a code is turned across the scan lines.
                byte[] rotated = new byte[luminance.length];
                for (int y = 0; y < height; y++) {
                    for (int x = 0; x < width; x++) {
                        rotated[(width - x - 1) * height + y] = luminance[y * width + x];
                    }
                }
                decoded = attempt(reader, rotated, height, width);
            }
            if (decoded == null) return null;
            var bytes = decoded.getRawBytes();
            Uint8Array rawBytes = null;
            if (bytes != null) {
                rawBytes = new Uint8Array(bytes.length);
                for (int i = 0; i < bytes.length; i++) rawBytes.set(i, (short) (bytes[i] & 255));
            }
            return result(decoded.getText(), name(decoded.getBarcodeFormat()), rawBytes);
        };
    }

    private static Result attempt(MultiFormatReader reader, byte[] luminance, int width, int height) {
        var source = new PlanarYUVLuminanceSource(luminance, width, height, 0, 0, width, height, false);
        try {
            return reader.decodeWithState(new BinaryBitmap(new HybridBinarizer(source)));
        } catch (ReaderException missing) {
            return null;
        } finally {
            reader.reset();
        }
    }

    private static String name(BarcodeFormat format) {
        return switch (format) {
            case QR_CODE -> "qr";
            case PDF_417 -> "pdf417";
            default -> format.name().toLowerCase(Locale.ROOT).replace('_', '-');
        };
    }

    @JSBody(params = {"text", "format", "bytes"}, script = "return {text, format, rawBytes: bytes && Array.from(bytes)};")
    private static native JSObject result(String text, String format, Uint8Array bytes);
}
