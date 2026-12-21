//! Text shaping for paint (Milestone 4).
//!
//! [`TextShaper`] turns a string into positioned glyph ids. The
//! fallback shaper needs no font at all (glyph id = Unicode code
//! point, advance = 0.5em — matching `FixedMeasurer(0.5)`), so the
//! display list always builds. The real shaper (feature `real-text`)
//! uses rustybuzz over fontdb, like `RealFontMeasurer` in
//! veyra-layout.

use crate::display::GlyphId;

/// One shaped glyph: glyph id (with its origin) plus its advance
/// in CSS px. The paint layer positions glyphs from the line
/// fragment's left edge and baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyphOut {
    pub glyph_id: GlyphId,
    pub advance: f32,
}

/// Shapes text into glyph ids + advances.
pub trait TextShaper {
    /// Shape `text` at `font_size` px. Returns one entry per
    /// character (no ligature merging in the fallback).
    fn shape_text(&self, text: &str, font_size: f32, family: &str, weight: u16)
        -> Vec<ShapedGlyphOut>;

    /// Path of the exact font file this shaper used for
    /// (`family`, `weight`), when the face comes from a file on
    /// disk. The display list records it in [`TextRun::font_path`]
    /// so the rasterizer loads the same file for indexed glyphs.
    /// `None` for shapers that do not resolve a file (the fallback
    /// shaper needs no font at all).
    fn font_path(&self, _family: &str, _weight: u16) -> Option<String> {
        None
    }

    /// Measure the advance width of `text` without shaping fully.
    fn measure_text(&self, text: &str, font_size: f32, family: &str, weight: u16) -> f32 {
        self.shape_text(text, font_size, family, weight)
            .iter()
            .map(|g| g.advance)
            .sum()
    }
}

/// Shaper that needs no font: glyph id = code point, advance =
/// 0.5em per character. Honest and deterministic; glyph *bitmaps*
/// still need a real font at raster time (see `raster.rs`).
#[derive(Debug, Clone, Copy, Default)]
pub struct FallbackShaper;

impl TextShaper for FallbackShaper {
    fn shape_text(
        &self,
        text: &str,
        font_size: f32,
        _family: &str,
        _weight: u16,
    ) -> Vec<ShapedGlyphOut> {
        text.chars()
            .map(|c| ShapedGlyphOut {
                glyph_id: GlyphId::CodePoint(c),
                advance: font_size * 0.5,
            })
            .collect()
    }
}

/// M206 (A200-M30): maximum cached (family, weight)
/// resolutions in [`ShapedTextShaper`]. The key is
/// page-controlled CSS text; when full the whole map is
/// cleared (re-resolve is the only cost). Families longer
/// than [`MAX_FONT_FAMILY_KEY_BYTES`] are resolved but
/// never retained as keys.
#[cfg(feature = "real-text")]
pub const MAX_SHAPER_FONT_CACHE_ENTRIES: usize = 128;
#[cfg(feature = "real-text")]
const MAX_FONT_FAMILY_KEY_BYTES: usize = 512;

/// One cached resolution: font bytes (+ face index) for
/// shaping and the source file path for the display list,
/// resolved together in ONE fontdb query + ONE file read.
#[cfg(feature = "real-text")]
#[derive(Debug, Clone, Default)]
struct CachedResolve {
    data: Option<(std::sync::Arc<Vec<u8>>, u32)>,
    path: Option<String>,
}

/// Real shaping via rustybuzz + fontdb. Only available with the
/// `real-text` feature (default OFF).
#[cfg(feature = "real-text")]
#[derive(Debug)]
pub struct ShapedTextShaper {
    db: std::sync::Arc<fontdb::Database>,
    /// M206 (A200-M30): resolution cache. Before this,
    /// EVERY `shape_text` call re-queried fontdb and
    /// re-read the whole font file from disk, and
    /// `font_path` queried again. Failures are cached too
    /// (the rasterizer's precedent) so a bogus family is
    /// resolved once, not once per text run.
    cache: std::sync::Mutex<std::collections::HashMap<(String, u16), CachedResolve>>,
}

#[cfg(feature = "real-text")]
impl ShapedTextShaper {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        ShapedTextShaper {
            db: std::sync::Arc::new(db),
            cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Cached (family, weight) resolution — one fontdb
    /// query + at most one font-file read per distinct
    /// pair (until the cap clears the map).
    fn resolve_entry(&self, family: &str, weight: u16) -> CachedResolve {
        let cacheable = family.len() <= MAX_FONT_FAMILY_KEY_BYTES;
        if cacheable {
            if let Ok(cache) = self.cache.lock() {
                if let Some(entry) = cache.get(&(family.to_string(), weight)) {
                    return entry.clone();
                }
            }
        }
        let entry = self.resolve_uncached(family, weight);
        if cacheable {
            if let Ok(mut cache) = self.cache.lock() {
                if cache.len() >= MAX_SHAPER_FONT_CACHE_ENTRIES {
                    cache.clear();
                }
                cache.insert((family.to_string(), weight), entry.clone());
            }
        }
        entry
    }

    fn resolve_uncached(&self, family: &str, weight: u16) -> CachedResolve {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            weight: fontdb::Weight(weight),
            ..Default::default()
        };
        let Some(info) = self.db.query(&query).and_then(|id| self.db.face(id)) else {
            return CachedResolve::default();
        };
        let face_index = info.index;
        let (data, path) = match &info.source {
            fontdb::Source::Binary(data) => {
                (Some(data.as_ref().as_ref().to_vec()), None)
            }
            fontdb::Source::File(path) => (
                std::fs::read(path).ok(),
                Some(path.to_string_lossy().into_owned()),
            ),
            fontdb::Source::SharedFile(path, data) => (
                Some(data.as_ref().as_ref().to_vec()),
                Some(path.to_string_lossy().into_owned()),
            ),
        };
        CachedResolve {
            data: data.map(|bytes| (std::sync::Arc::new(bytes), face_index)),
            path,
        }
    }

    /// M206 (A200-M30): cached resolutions currently held
    /// (≤ [`MAX_SHAPER_FONT_CACHE_ENTRIES`]).
    pub fn font_cache_len(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }
}

#[cfg(feature = "real-text")]
impl TextShaper for ShapedTextShaper {
    fn shape_text(
        &self,
        text: &str,
        font_size: f32,
        family: &str,
        weight: u16,
    ) -> Vec<ShapedGlyphOut> {
        let Some((data, face_index)) = self.resolve_entry(family, weight).data else {
            // No matching font: fall back to code points so the
            // display list still builds.
            return FallbackShaper.shape_text(text, font_size, family, weight);
        };
        let Some(face) = rustybuzz::Face::from_slice(&data, face_index) else {
            return FallbackShaper.shape_text(text, font_size, family, weight);
        };
        let units_per_em = face.units_per_em() as f32;
        if units_per_em <= 0.0 {
            return FallbackShaper.shape_text(text, font_size, family, weight);
        }
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        let output = rustybuzz::shape(&face, &[], buffer);
        let scale = font_size / units_per_em;
        output
            .glyph_infos()
            .iter()
            .zip(output.glyph_positions().iter())
            .map(|(info, pos)| ShapedGlyphOut {
                // rustybuzz glyph ids are font-specific indices,
                // NOT code points — record the origin so the
                // rasterizer uses rasterize_indexed on the same
                // font file (see TextRun::font_path).
                glyph_id: GlyphId::Index(info.glyph_id),
                advance: pos.x_advance as f32 * scale,
            })
            .collect()
    }

    fn font_path(&self, family: &str, weight: u16) -> Option<String> {
        self.resolve_entry(family, weight).path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_shaper_basics() {
        let s = FallbackShaper;
        let glyphs = s.shape_text("Hi!", 16.0, "sans-serif", 400);
        assert_eq!(glyphs.len(), 3);
        assert_eq!(glyphs[0].glyph_id, GlyphId::CodePoint('H'));
        assert_eq!(glyphs[1].glyph_id, GlyphId::CodePoint('i'));
        assert!((glyphs[0].advance - 8.0).abs() < f32::EPSILON);
        assert!((s.measure_text("Hi!", 16.0, "sans-serif", 400) - 24.0).abs() < 0.001);
        assert!(s.shape_text("", 16.0, "sans-serif", 400).is_empty());
        // The fallback shaper resolves no font file.
        assert_eq!(s.font_path("sans-serif", 400), None);
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn real_shaper_uses_rustybuzz() {
        let s = ShapedTextShaper::new();
        let glyphs = s.shape_text("Hello", 16.0, "DejaVu Sans", 400);
        assert_eq!(glyphs.len(), 5);
        // Real shaping: advances vary by glyph and are not all 8px.
        assert!(glyphs.iter().any(|g| (g.advance - 8.0).abs() > 0.01));
        assert!(glyphs.iter().all(|g| g.advance > 0.0));
        // Shaped glyphs are font indices, never code points, and
        // the shaper records the exact font file they belong to.
        assert!(glyphs
            .iter()
            .all(|g| matches!(g.glyph_id, GlyphId::Index(_))));
        let path = s.font_path("DejaVu Sans", 400);
        assert!(path.is_some(), "DejaVu Sans must resolve to a file");
        assert!(std::path::Path::new(path.as_ref().unwrap()).exists());
    }

    /// M206 A200-M30: resolutions are cached (one entry per
    /// distinct family/weight, repeats do not grow the map)
    /// and the map caps instead of growing without bound
    /// on bogus page-controlled families.
    #[test]
    #[cfg(feature = "real-text")]
    fn m206_shaper_font_cache_capped() {
        let s = ShapedTextShaper::new();
        let _ = s.shape_text("Hello", 16.0, "DejaVu Sans", 400);
        let _ = s.font_path("DejaVu Sans", 400);
        assert_eq!(s.font_cache_len(), 1, "shape+path share one resolution");
        let _ = s.shape_text("World", 16.0, "DejaVu Sans", 400);
        assert_eq!(s.font_cache_len(), 1, "repeat must hit the cache");
        for i in 0..200 {
            let fam = format!("Bogus Family {i}");
            let _ = s.shape_text("x", 16.0, &fam, 400);
        }
        assert!(
            s.font_cache_len() <= MAX_SHAPER_FONT_CACHE_ENTRIES,
            "cache {} exceeds cap",
            s.font_cache_len()
        );
        // Huge family keys are never retained.
        let before = s.font_cache_len();
        let huge = "x".repeat(4096);
        let _ = s.shape_text("x", 16.0, &huge, 400);
        assert_eq!(s.font_cache_len(), before);
    }
}
