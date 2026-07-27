//! Pure helpers for preparing original-screenshot PNG bytes for OCR.
//!
//! Annotations are never involved here — callers pass original pixels only.

use image::{ImageBuffer, ImageEncoder, RgbaImage, codecs::png::PngEncoder};

use super::OcrError;

/// Axis-aligned crop in original-image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Encode original RGBA pixels as PNG for OCR.
///
/// When `crop` is `Some` and valid (non-zero, inside bounds), only that region
/// is encoded. Otherwise the full image is encoded.
pub fn encode_ocr_png(
    rgba: &[u8],
    width: u32,
    height: u32,
    crop: Option<PixelCrop>,
) -> Result<Vec<u8>, OcrError> {
    if width == 0 || height == 0 {
        return Err(OcrError::Encode(
            "original image has zero width or height".to_string(),
        ));
    }

    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| OcrError::Encode("image dimensions overflow".to_string()))?;
    if rgba.len() != expected {
        return Err(OcrError::Encode(format!(
            "RGBA buffer length {} does not match {}x{} image",
            rgba.len(),
            width,
            height
        )));
    }

    let full: RgbaImage = ImageBuffer::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| OcrError::Encode("failed to wrap RGBA buffer as image".to_string()))?;

    let image = match crop.and_then(|c| normalize_crop(c, width, height)) {
        Some(c) => image::imageops::crop_imm(&full, c.x, c.y, c.width, c.height).to_image(),
        None => full,
    };

    encode_png(&image)
}

fn normalize_crop(crop: PixelCrop, width: u32, height: u32) -> Option<PixelCrop> {
    if crop.width == 0 || crop.height == 0 {
        return None;
    }
    if crop.x >= width || crop.y >= height {
        return None;
    }

    let max_w = width - crop.x;
    let max_h = height - crop.y;
    let width = crop.width.min(max_w);
    let height = crop.height.min(max_h);
    if width == 0 || height == 0 {
        return None;
    }

    Some(PixelCrop {
        x: crop.x,
        y: crop.y,
        width,
        height,
    })
}

fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, OcrError> {
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| OcrError::Encode(e.to_string()))?;
    Ok(out)
}

/// Decode a PNG produced by [`encode_ocr_png`] back to RGBA (test / verification helper).
#[cfg(test)]
fn decode_png_rgba(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(png)
        .expect("png decodes")
        .to_rgba8();
    let (w, h) = img.dimensions();
    (w, h, img.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a WxH RGBA buffer where each pixel encodes its (x,y) in R/G channels.
    fn patterned(width: u32, height: u32) -> Vec<u8> {
        let mut buf = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                buf.push((x % 256) as u8);
                buf.push((y % 256) as u8);
                buf.push(0);
                buf.push(255);
            }
        }
        buf
    }

    #[test]
    fn encode_ocr_png_without_crop_keeps_full_original_dimensions() {
        let rgba = patterned(4, 3);
        let png = encode_ocr_png(&rgba, 4, 3, None).unwrap();
        let (w, h, out) = decode_png_rgba(&png);
        assert_eq!((w, h), (4, 3));
        assert_eq!(out, rgba);
    }

    #[test]
    fn encode_ocr_png_with_crop_sends_only_cropped_original_pixels() {
        // 4x3 image; crop 2x2 starting at (1,1) → pixels (1,1),(2,1),(1,2),(2,2)
        let rgba = patterned(4, 3);
        let png = encode_ocr_png(
            &rgba,
            4,
            3,
            Some(PixelCrop {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            }),
        )
        .unwrap();

        let (w, h, out) = decode_png_rgba(&png);
        assert_eq!((w, h), (2, 2));

        // Independent expected values from the pattern formula (not re-sliced via the helper).
        let expected = vec![
            1, 1, 0, 255, // (1,1)
            2, 1, 0, 255, // (2,1)
            1, 2, 0, 255, // (1,2)
            2, 2, 0, 255, // (2,2)
        ];
        assert_eq!(out, expected);
    }

    #[test]
    fn encode_ocr_png_treats_zero_size_crop_as_full_image() {
        let rgba = patterned(2, 2);
        let png = encode_ocr_png(
            &rgba,
            2,
            2,
            Some(PixelCrop {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            }),
        )
        .unwrap();
        let (w, h, _) = decode_png_rgba(&png);
        assert_eq!((w, h), (2, 2));
    }

    #[test]
    fn encode_ocr_png_rejects_mismatched_buffer_length() {
        let err = encode_ocr_png(&[0; 3], 2, 2, None).unwrap_err();
        assert!(matches!(err, OcrError::Encode(_)));
    }
}
