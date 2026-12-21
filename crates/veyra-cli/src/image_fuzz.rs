//! `veyra image-fuzz` — mutation fuzzer for the image decoder (M8).
//!
//! Random bytes (sometimes seeded with a real image header, a
//! real magic, or a `data:` URL wrapper) into `decode_image` and
//! `decode_data_image`, under `catch_unwind` with the same
//! deterministic xorshift RNG as the other fuzzers. A decoder must
//! never panic on hostile input: garbage and truncated files are
//! `Err`, never a crash. Decoded pixels are also bounded: a
//! successful decode must respect `MAX_DECODED_PIXELS`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use crate::fuzz::Rng;

#[cfg(feature = "resources")]
use veyra_engine_api::{decode_image, decode_data_image, MAX_DECODED_PIXELS};

/// Real file magics, so the fuzzer reaches the decoders' inner
/// paths instead of only the format-sniffing rejection.
const MAGICS: &[&[u8]] = &[
    b"\x89PNG\r\n\x1a\n",           // PNG
    b"\xff\xd8\xff\xe0",            // JPEG (JFIF)
    b"\xff\xd8\xff\xe1",            // JPEG (EXIF)
    b"GIF89a",                     // GIF
    b"GIF87a",                     // GIF
    b"RIFF\x00\x00\x00\x00WEBP",   // WebP
    b"BM",                         // BMP (unsupported here)
    b"",                           // no magic at all
];

const CONTENT_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/svg+xml",
    "image/bmp",
    "text/plain",
    "",
];

fn random_image_bytes(rng: &mut Rng) -> Vec<u8> {
    let magic = MAGICS[(rng.next() % MAGICS.len() as u64) as usize];
    let mut out = magic.to_vec();
    // Sometimes a plausible header tail, sometimes pure noise,
    // sometimes a truncation of a real-ish file.
    let tail_len = match rng.next() % 5 {
        0 => 0,
        1 => (rng.next() % 32) as usize,
        2 => (rng.next() % 512) as usize,
        3 => (rng.next() % 4096) as usize,
        _ => (rng.next() % 64) as usize,
    };
    for _ in 0..tail_len {
        // Structured bytes (small values, plausible lengths) half
        // the time; uniform noise the other half.
        let b = if rng.next() % 2 == 0 {
            (rng.next() % 16) as u8
        } else {
            rng.next() as u8
        };
        out.push(b);
    }
    out
}

/// Run the image fuzzer. Returns 0 when no iteration panicked and
/// no decoded image exceeded the pixel cap.
#[cfg(feature = "resources")]
pub fn run_image_fuzz(iterations: usize, seed: u64) -> i32 {
    let mut rng = Rng(seed);
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);

    println!("veyra image-fuzz: {iterations} iterations, seed 0x{seed:016x}");
    println!("  part (a): random bytes → decode_image");
    for i in 0..iterations {
        let bytes = random_image_bytes(&mut rng);
        let content_type =
            CONTENT_TYPES[(rng.next() % CONTENT_TYPES.len() as u64) as usize].to_string();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(img) = decode_image(&bytes, &content_type) {
                let pixels = img.width as usize * img.height as usize;
                assert!(pixels <= MAX_DECODED_PIXELS as usize);
                assert_eq!(img.rgba.len(), pixels * 4);
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if elapsed > 100_000 {
            eprintln!("SLOW (part a) iteration {i}: {elapsed} µs len={} ct={content_type:?}", bytes.len());
        }
        if result.is_err() {
            panics += 1;
            eprintln!(
                "PANIC (part a) on iteration {i}: len={} ct={content_type:?} head={:02x?}",
                bytes.len(),
                &bytes[..bytes.len().min(16)]
            );
        }
    }

    println!("  part (b): random data: URLs → decode_data_image");
    for i in 0..iterations {
        let bytes = random_image_bytes(&mut rng);
        let mime = match rng.next() % 4 {
            0 => "image/png",
            1 => "image/jpeg",
            2 => "image/gif",
            _ => "image/webp",
        };
        // Hand-rolled base64 here (the fuzzer must not depend on
        // the decoder's own base64): alphabet + padding, sometimes
        // corrupted on purpose.
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::new();
        for chunk in bytes.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            b64.push(ALPHABET[(n >> 18) as usize & 63] as char);
            b64.push(ALPHABET[(n >> 12) as usize & 63] as char);
            b64.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
            b64.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
        }
        if rng.next() % 4 == 0 && !b64.is_empty() {
            // Corrupt one character.
            let at = (rng.next() % b64.len() as u64) as usize;
            b64.replace_range(at..at + 1, "!");
        }
        let url = format!("data:{mime};base64,{b64}");
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Some(Ok(img)) = decode_data_image(&url) {
                let pixels = img.width as usize * img.height as usize;
                assert!(pixels <= MAX_DECODED_PIXELS as usize);
                assert_eq!(img.rgba.len(), pixels * 4);
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part b) on iteration {i}: url={url:.120}...");
        }
    }

    println!(
        "image-fuzz: {panics} panics / {} iterations (slowest iteration {}: {} µs)",
        iterations * 2,
        slowest.1,
        slowest.0
    );
    if panics == 0 {
        0
    } else {
        1
    }
}

/// Without the `resources` feature there is no decoder to fuzz.
#[cfg(not(feature = "resources"))]
pub fn run_image_fuzz(_iterations: usize, _seed: u64) -> i32 {
    eprintln!("veyra image-fuzz: resources disabled — this build was compiled without the `resources` feature");
    1
}
