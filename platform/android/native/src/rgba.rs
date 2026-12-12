use std::sync::Arc;

pub(crate) fn zeroed_pixels(size: usize) -> Arc<[u8]> {
    // SAFETY: Every byte is zero-initialized, and zero is a valid u8.
    unsafe { Arc::<[u8]>::new_zeroed_slice(size).assume_init() }
}

// Copies one row at a time so un-premultiplying reads pixels that are already in cache.
pub(crate) fn frame(decoded: &[u8], stride: usize, width: u32) -> Arc<[u8]> {
    let row = width as usize * 4;
    let mut pixels = zeroed_pixels(decoded.len() / stride * row);
    let output = Arc::get_mut(&mut pixels).expect("a new frame is unshared");
    for (source, target) in decoded
        .chunks_exact(stride)
        .zip(output.chunks_exact_mut(row))
    {
        target.copy_from_slice(&source[..row]);
        unpremultiply(target);
    }
    pixels
}

pub(crate) fn unpremultiply(pixels: &mut [u8]) {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    let pixels = {
        use std::arch::aarch64::{vld4q_u8, vminvq_u8};
        let (blocks, tail) = pixels.as_chunks_mut::<64>();
        for block in blocks {
            // SAFETY: Each block is exactly 16 RGBA pixels. NEON's interleaved
            // load separates the alpha bytes without any alignment requirement.
            let opaque = unsafe { vminvq_u8(vld4q_u8(block.as_ptr()).3) == 255 };
            if !opaque {
                convert(block);
            }
        }
        tail
    };
    convert(pixels);
}

fn convert(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_rows_keep_opaque_rgb_and_convert_alpha_inside_and_after_vector_blocks() {
        let mut row = [21, 48, 9, 255].repeat(35);
        row[64..68].copy_from_slice(&[64, 32, 0, 128]);
        row[124..128].copy_from_slice(&[0, 0, 0, 0]);
        row[136..140].copy_from_slice(&[17, 34, 85, 85]);
        let mut expected = row.clone();
        expected[64..68].copy_from_slice(&[128, 64, 0, 128]);
        expected[136..140].copy_from_slice(&[51, 102, 255, 85]);
        row.extend_from_slice(&[99; 12]);
        let source = row.repeat(2);
        assert_eq!(&*frame(&source, row.len(), 35), expected.repeat(2));
        assert_eq!(&source[64..68], &[64, 32, 0, 128]);
    }
}
