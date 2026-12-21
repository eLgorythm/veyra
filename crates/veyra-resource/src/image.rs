//! Image decoding: `image 0.25` (PNG/JPEG/GIF/WebP) into plain RGBA8.
//!
//! The content-type selects the decoder — the format is never
//! guessed from magic bytes, so a JPEG served as `image/png` fails
//! honestly instead of decoding by accident. GIF decodes the first
//! frame only (no animation in M8).

use std::rc::Rc;

/// One decoded image: RGBA8, row-major, `width * height * 4` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl DecodedImage {
    /// Bytes per pixel is always 4; `None` when the buffer does not
    /// match the dimensions (a host bug, never a decode result).
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y * self.width + x) * 4) as usize;
        Some([
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ])
    }
}

/// Maximum decoded pixels per image (4096 x 4096 = 64 MiB RGBA).
/// A small PNG can decompress into a huge raster (zip bomb), so the
/// per-resource byte cap alone is not enough — this bounds the
/// decoded allocation.
pub const MAX_DECODED_PIXELS: u64 = 16_777_216;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The `image` crate is not compiled in (feature `resources` off).
    Unsupported,
    /// The bytes are not a valid image of the claimed format.
    Invalid,
    /// The image decodes but exceeds `MAX_DECODED_PIXELS`.
    TooLarge,
    /// No decoder for this content-type.
    UnsupportedFormat,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Unsupported => write!(f, "image decoding disabled in this build"),
            DecodeError::Invalid => write!(f, "invalid image data"),
            DecodeError::TooLarge => write!(
                f,
                "decoded image exceeds the {MAX_DECODED_PIXELS} pixel cap"
            ),
            DecodeError::UnsupportedFormat => write!(f, "unsupported image format"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Decode `bytes` as the image format named by `content_type`
/// (`image/png`, `image/jpeg`, `image/gif`, `image/webp`).
/// Anything else is `UnsupportedFormat`; garbage bytes are
/// `Invalid`, never a panic.
#[cfg(feature = "resources")]
pub fn decode_image(bytes: &[u8], content_type: &str) -> Result<DecodedImage, DecodeError> {
    use image::{ImageFormat, ImageReader};
    use std::io::Cursor;

    let format = match content_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::WebP,
        _ => return Err(DecodeError::UnsupportedFormat),
    };
    let img = ImageReader::with_format(Cursor::new(bytes), format)
        .decode()
        .map_err(|_| DecodeError::Invalid)?;
    let (width, height) = (img.width(), img.height());
    if width as u64 * height as u64 > MAX_DECODED_PIXELS {
        return Err(DecodeError::TooLarge);
    }
    let rgba = img.to_rgba8();
    debug_assert_eq!(rgba.len(), width as usize * height as usize * 4);
    Ok(DecodedImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

/// No decoder in this build: every decode fails honestly.
#[cfg(not(feature = "resources"))]
pub fn decode_image(_bytes: &[u8], _content_type: &str) -> Result<DecodedImage, DecodeError> {
    Err(DecodeError::Unsupported)
}

/// Decode a `data:image/<fmt>;base64,<payload>` URL inline (no
/// network fetch). Returns `None` when the URL is not a base64
/// data-image URL; `Some(Err(..))` when it claims to be one but the
/// payload or the image is bad.
pub fn decode_data_image(url: &str) -> Option<Result<Rc<DecodedImage>, DecodeError>> {
    let parsed = parse_data_image(url)?;
    Some(match parsed {
        Ok((media_type, bytes)) => decode_image(&bytes, &media_type).map(Rc::new),
        Err(e) => Err(e),
    })
}

/// Parse a `data:<media-type>;base64,<payload>` URL into its media
/// type and raw (base64-decoded) bytes. `None` when it is not a
/// base64 data-image URL at all; `Some(Err(Invalid))` when it
/// claims to be one but the payload is not valid base64.
pub fn parse_data_image(url: &str) -> Option<Result<(String, Vec<u8>), DecodeError>> {
    let rest = url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let (media_type, base64) = match meta.split_once(';') {
        Some((mt, enc)) if enc.eq_ignore_ascii_case("base64") => (mt.trim(), true),
        _ => return None,
    };
    if !base64 || !media_type.starts_with("image/") {
        return None;
    }
    match decode_base64(payload) {
        Some(bytes) => Some(Ok((media_type.to_string(), bytes))),
        None => Some(Err(DecodeError::Invalid)),
    }
}

/// Strict base64 decoder (standard alphabet, `=` padding only at
/// the end, no whitespace, no missing padding). Public so shells,
/// benches and tests can embed binary fixtures as base64 literals
/// without a new dependency. Returns `None` on any malformed input.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            b'=' => Some(0),
            _ => None,
        }
    };
    // `=` may only appear as the last one or two characters.
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || bytes[..bytes.len() - pad].contains(&b'=') {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let mut n: u32 = 0;
        for &b in chunk {
            n = (n << 6) | val(b)? as u32;
        }
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
    }
    out.truncate(out.len() - pad);
    Some(out)
}

/// Strict base64 encoder (standard alphabet, `=` padding), the
/// inverse of `decode_base64`. Public for the same reason:
/// shells and the DevTools server embed binary payloads (PNG
/// screenshots) as base64 literals without a new dependency.
/// Promoted from the test-only helper in M21 — same algorithm,
/// now with its own round-trip test below.
pub fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = ((chunk[0] as u32) << 16)
            | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8)
            | (chunk.get(2).copied().unwrap_or(0) as u32);
        out.push(ALPHABET[(n >> 18 & 63) as usize] as char);
        out.push(ALPHABET[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6 & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "resources")]
    fn encode_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        #[cfg(feature = "resources")]
        {
            use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
            use std::io::Cursor;
            let raw = RgbaImage::from_pixel(w, h, Rgba(rgba));
            let img = DynamicImage::ImageRgba8(raw);
            let mut buf = Vec::new();
            img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
                .unwrap();
            buf
        }
        #[cfg(not(feature = "resources"))]
        {
            let _ = (w, h, rgba);
            Vec::new()
        }
    }

    #[test]
    #[cfg(feature = "resources")]
    fn decode_png_roundtrip() {
        let bytes = encode_png(3, 2, [9, 8, 7, 255]);
        let img = decode_image(&bytes, "image/png").unwrap();
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(img.pixel(0, 0), Some([9, 8, 7, 255]));
        assert_eq!(img.pixel(2, 1), Some([9, 8, 7, 255]));
        assert_eq!(img.pixel(3, 0), None);
    }

    #[test]
    #[cfg(feature = "resources")]
    fn decode_rejects_wrong_format_and_garbage() {
        let png = encode_png(2, 2, [255, 0, 0, 255]);
        // A PNG served as JPEG must not decode by magic bytes.
        assert_eq!(
            decode_image(&png, "image/jpeg").unwrap_err(),
            DecodeError::Invalid
        );
        assert_eq!(
            decode_image(&[0u8; 64], "image/png").unwrap_err(),
            DecodeError::Invalid
        );
        assert_eq!(
            decode_image(&png, "image/tiff").unwrap_err(),
            DecodeError::UnsupportedFormat
        );
        // Truncated PNG.
        assert_eq!(
            decode_image(&png[..10], "image/png").unwrap_err(),
            DecodeError::Invalid
        );
    }

    #[test]
    #[cfg(feature = "resources")]
    fn decode_jpeg_gif_webp() {
        use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
        use std::io::Cursor;
        let raw = RgbaImage::from_pixel(2, 2, Rgba([200, 100, 50, 255]));
        let img = DynamicImage::ImageRgba8(raw);
        for (fmt, ct) in [
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::Gif, "image/gif"),
            (ImageFormat::WebP, "image/webp"),
        ] {
            let mut buf = Vec::new();
            img.write_to(&mut Cursor::new(&mut buf), fmt).unwrap();
            let dec = decode_image(&buf, ct).unwrap();
            assert_eq!((dec.width, dec.height), (2, 2), "{ct}");
        }
    }

    #[test]
    fn base64_decoder_vectors() {
        assert_eq!(decode_base64(""), Some(Vec::new()));
        assert_eq!(decode_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGVsbG8"), None); // length not a multiple of 4
        assert_eq!(decode_base64("aGVs=bG8="), None); // `=` in the middle
        assert_eq!(decode_base64("aGVs bG8="), None); // whitespace
        assert_eq!(decode_base64("!!!="), None);
        assert_eq!(decode_base64("YWI="), Some(b"ab".to_vec()));
        assert_eq!(decode_base64("YQ=="), Some(b"a".to_vec()));
    }

    #[test]
    fn encode_base64_vectors_and_round_trip() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"a"), "YQ==");
        assert_eq!(encode_base64(b"ab"), "YWI=");
        assert_eq!(encode_base64(b"abc"), "YWJj");
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
        // Round-trip over every length class 0..=8 and all byte values.
        for len in 0..=8usize {
            let bytes: Vec<u8> = (0..len as u8).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect();
            assert_eq!(decode_base64(&encode_base64(&bytes)), Some(bytes));
        }
        let all: Vec<u8> = (0..=255u8).collect();
        assert_eq!(decode_base64(&encode_base64(&all)), Some(all));
    }

    #[test]
    #[cfg(feature = "resources")]
    fn data_image_url_decodes() {
        // 1x1 red PNG, base64 (produced by the encoder above).
        let png = encode_png(1, 1, [255, 0, 0, 255]);
        let b64 = encode_base64(&png);
        let url = format!("data:image/png;base64,{b64}");
        let img = decode_data_image(&url).unwrap().unwrap();
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(img.pixel(0, 0), Some([255, 0, 0, 255]));
        assert!(decode_data_image("data:text/plain;base64,aGk=").is_none());
        assert!(decode_data_image("data:image/png,not-base64").is_none());
        assert!(decode_data_image("data:image/png;base64,!!!=").unwrap().is_err());
    }

    #[test]
    #[cfg(not(feature = "resources"))]
    fn decode_without_feature_fails_honestly() {
        assert_eq!(
            decode_image(&[0u8; 16], "image/png").unwrap_err(),
            DecodeError::Unsupported
        );
    }
}
