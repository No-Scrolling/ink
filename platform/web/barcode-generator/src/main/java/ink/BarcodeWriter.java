package ink;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.EncodeHintType;
import com.google.zxing.MultiFormatWriter;
import java.nio.charset.Charset;
import java.nio.charset.UnsupportedCharsetException;
import java.util.EnumMap;
import org.teavm.jso.JSBody;
import org.teavm.jso.JSExport;
import org.teavm.jso.JSObject;
import org.teavm.jso.typedarrays.Uint8Array;

public final class BarcodeWriter {
    @JSBody(params = {"width", "height", "modules"}, script = "return {width, height, modules};")
    private static native JSObject result(int width, int height, Uint8Array modules);

    @JSBody(params = "error", script = "return {error};")
    private static native JSObject failure(String error);

    public static boolean isCharsetSupported(String name) {
        try {
            Charset.forName(name);
            return true;
        } catch (UnsupportedCharsetException unsupported) {
            return false;
        }
    }

    static BarcodeFormat format(String name) {
        return switch (name) {
            case "qr" -> BarcodeFormat.QR_CODE;
            case "aztec" -> BarcodeFormat.AZTEC;
            case "data-matrix" -> BarcodeFormat.DATA_MATRIX;
            case "pdf417" -> BarcodeFormat.PDF_417;
            case "ean-13" -> BarcodeFormat.EAN_13;
            case "ean-8" -> BarcodeFormat.EAN_8;
            case "upc-a" -> BarcodeFormat.UPC_A;
            case "upc-e" -> BarcodeFormat.UPC_E;
            case "code-39" -> BarcodeFormat.CODE_39;
            case "code-93" -> BarcodeFormat.CODE_93;
            case "code-128" -> BarcodeFormat.CODE_128;
            case "itf" -> BarcodeFormat.ITF;
            case "codabar" -> BarcodeFormat.CODABAR;
            default -> throw new IllegalArgumentException("Unsupported barcode format");
        };
    }

    @JSExport
    public static JSObject encode(String name, String value) {
        try {
            var format = format(name);
            var hints = new EnumMap<EncodeHintType, Object>(EncodeHintType.class);
            hints.put(EncodeHintType.CHARACTER_SET, "UTF-8");
            if (format == BarcodeFormat.QR_CODE || format == BarcodeFormat.PDF_417) {
                hints.put(EncodeHintType.MARGIN, 2);
            }

            var matrix = new MultiFormatWriter().encode(value, format, 0, 0, hints);
            int width = matrix.getWidth();
            int height = matrix.getHeight();
            var modules = new Uint8Array(width * height);
            for (int y = 0; y < height; y++) {
                for (int x = 0; x < width; x++) {
                    if (matrix.get(x, y)) modules.set(y * width + x, (short) 1);
                }
            }
            return result(width, height, modules);
        } catch (Exception error) {
            String message = error.getMessage();
            return failure(message == null ? "Could not generate barcode" : message);
        }
    }
}
