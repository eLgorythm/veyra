//! Software rasterization for Veyra Core (Milestone 4).
//!
//! [`Rasterizer`] turns a [`DisplayList`] into a [`Pixmap`] of
//! straight (non-premultiplied) RGBA bytes.
//!
//! - [`NullRasterizer`] is always available: it counts items and
//!   returns a blank pixmap (renders nothing — never fake pixels).
//! - [`TinySkiaRasterizer`] (feature `skia`, default ON) renders
//!   with tiny-skia 0.11 + fontdue 0.9, verified by the M4 raster
//!   spike. Known limitations, all documented:
//!   - Box-shadow blur: tiny-skia 0.11 has no blur filter, so outer
//!     shadows are drawn as solid offset rects. Inset shadows are
//!     skipped entirely.
//!   - `dotted`/`dashed`/`double`/groove/ridge/inset/outset borders
//!     are drawn solid (the display list records the real style).
//!   - Glyphs are rendered according to their origin
//!     (`GlyphId`): code-point glyphs with
//!     `fontdue::Font::rasterize(char, px)`, font-index glyphs
//!     with `fontdue::Font::rasterize_indexed(index: u16, px)`
//!     on the exact font file recorded in `TextRun::font_path`
//!     (a per-path font cache avoids re-reading the file).
//!     An index that does not fit in a `u16`, or is at/above the
//!     font's glyph count, is skipped and counted
//!     (`skipped_glyph_count`) — `rasterize_indexed` indexes the
//!     glyph table directly and would panic otherwise. If the
//!     recorded font file cannot be loaded, the rasterizer falls
//!     back to the family/weight-resolved font and counts it
//!     (`font_path_fallback_count`); it never panics and never
//!     silently renders indexed glyphs with a different font
//!     without counting the fallback.
//!   - Opacity groups render the group into a transparent layer
//!     pixmap and composite it with `PixmapPaint.opacity`.
//!   - Pixels are rounded to device pixels at the rasterizer
//!     boundary only (rect edges are rounded to the nearest
//!     integer pixel when converting to tiny-skia `Rect`s).

#[cfg(feature = "skia")]
use veyra_layout::LayoutRect;

use crate::display::{DisplayList, PaintColor};
#[cfg(feature = "skia")]
use crate::display::{CornerRadii, DisplayItem};

/// Straight-RGBA pixel buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA bytes, `width * height * 4` long.
    pub rgba: Vec<u8>,
}

/// M203 A200-H34: hard caps on any single raster allocation.
/// A scroll layer (or a display list) covering 100k×100k px of
/// content must degrade to a capped raster — content past the
/// cap is blank — instead of allocating tens of GB / OOM.
/// `MAX_PIXMAP_PIXELS` matches the canvas cap (`canvas.rs`).
pub const MAX_PIXMAP_DIM: u32 = 16_384;
pub const MAX_PIXMAP_PIXELS: u64 = 1 << 24;

/// Clamp a raster size to [`MAX_PIXMAP_DIM`] per axis and
/// [`MAX_PIXMAP_PIXELS`] total. Width is kept preferentially
/// (height shrinks), so the top of the content survives.
pub fn capped_pixmap_size(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (width, height);
    }
    let w = width.min(MAX_PIXMAP_DIM);
    let mut h = height.min(MAX_PIXMAP_DIM);
    if (w as u64) * (h as u64) > MAX_PIXMAP_PIXELS {
        h = (MAX_PIXMAP_PIXELS / w as u64) as u32;
    }
    (w, h.max(1))
}

/// M246: is a named font family actually available to the
/// rasterizer (`document.fonts.check` honesty)? Generic
/// families always resolve. With `real-text` the system
/// fontdb answers (loaded once, lazily — only when a page
/// asks); without it, only the well-known DejaVu/Liberation
/// paths the fallback resolver itself uses count.
pub fn system_font_available(family: &str) -> bool {
    let lower = family.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "serif" | "sans-serif" | "monospace" | "cursive" | "fantasy" | "system-ui"
            | "ui-serif" | "ui-sans-serif" | "ui-monospace" | "ui-rounded" | "math"
            | "emoji" | "fangsong"
    ) {
        return true;
    }
    #[cfg(feature = "real-text")]
    {
        use std::sync::OnceLock;
        static DB: OnceLock<fontdb::Database> = OnceLock::new();
        let db = DB.get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            db
        });
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family.trim().trim_matches(['"', '\'']))],
            ..Default::default()
        };
        return db.query(&query).is_some();
    }
    #[cfg(not(feature = "real-text"))]
    {
        let known: &[(&str, &str)] = &[
            ("dejavu sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
            ("dejavu serif", "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"),
            ("dejavu sans mono", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
            ("liberation sans", "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
            ("liberation serif", "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf"),
            ("liberation mono", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
        ];
        known
            .iter()
            .any(|(name, path)| *name == lower && std::path::Path::new(path).exists())
    }
}

impl Pixmap {
    /// Allocate a transparent pixmap. Sizes past the H34 caps
    /// are clamped (see [`capped_pixmap_size`]); `width`/`height`
    /// report the size actually allocated.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = capped_pixmap_size(width, height);
        Pixmap {
            width,
            height,
            rgba: vec![0; (width as usize) * (height as usize) * 4],
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<PaintColor> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y * self.width + x) * 4) as usize;
        Some(PaintColor {
            r: self.rgba[i],
            g: self.rgba[i + 1],
            b: self.rgba[i + 2],
            a: self.rgba[i + 3],
        })
    }

    /// True when every pixel is fully transparent.
    pub fn is_blank(&self) -> bool {
        self.rgba.iter().skip(3).step_by(4).all(|&a| a == 0)
    }
}

/// Turns a display list into pixels.
pub trait Rasterizer {
    fn rasterize(&mut self, list: &DisplayList) -> Pixmap;
}

/// Counts items and returns a blank pixmap. Always available; used
/// when the `skia` feature is off and by tests that only care about
/// the display list.
#[derive(Debug, Default)]
pub struct NullRasterizer {
    pub rendered_items: usize,
}

impl Rasterizer for NullRasterizer {
    fn rasterize(&mut self, list: &DisplayList) -> Pixmap {
        self.rendered_items = list.items.len();
        Pixmap::new(list.size.width as u32, list.size.height as u32)
    }
}

/// Encode a pixmap as PNG bytes (feature `skia` only).
#[cfg(feature = "skia")]
pub fn encode_png(pixmap: &Pixmap) -> Vec<u8> {
    use std::io::Cursor;
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), pixmap.width, pixmap.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("PNG header write");
        writer
            .write_image_data(&pixmap.rgba)
            .expect("PNG image data write");
    }
    out
}

// ---------------------------------------------------------------------
// tiny-skia rasterizer (feature `skia`)
// ---------------------------------------------------------------------

#[cfg(feature = "skia")]
mod skia_impl {
    use std::collections::HashMap;

    use tiny_skia::{
        BlendMode, Color, FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap as SkPixmap,
        PixmapPaint, Rect as SkRect, Shader, Stroke, Transform as SkTransform,
    };

    use super::*;
    use crate::display::{GlyphId, Shadow, TextRun};
    use veyra_resource::DecodedImage;

    /// M203 A200-H33: maximum nested opacity-group depth that
    /// gets its own full-target layer. Each live layer is a
    /// full-viewport pixmap held for the whole subtree render,
    /// so unbounded nesting is unbounded memory (and recursion).
    /// Groups past the cap render inline with their opacity
    /// ignored (counted in `capped_opacity_group_count`).
    pub const MAX_OPACITY_DEPTH: usize = 16;
    /// M203 A200-H33: maximum total pixels of simultaneously
    /// live opacity layers (32M px = 128 MiB RGBA worst case,
    /// reached only at huge viewports before the depth cap).
    pub const MAX_LIVE_OPACITY_LAYER_PIXELS: u64 = 1 << 25;
    /// M203 A200-H32: maximum tile draws for one repeating
    /// background after visible-range culling (the pattern fast
    /// path handles the common integer-aligned tiny-tile case
    /// far below this). Past it the background is truncated and
    /// counted in `capped_background_tile_count`.
    pub const MAX_BACKGROUND_TILE_DRAWS: u64 = 1_000_000;
    /// M206 (A200-M30): maximum cached fonts per map
    /// (`fonts` / `fonts_by_path`). Keys are page-controlled
    /// family/path strings; both maps used to grow without
    /// bound. When full the map is cleared (re-load is the
    /// only cost). Keys longer than `MAX_FONT_KEY_BYTES`
    /// are loaded but never retained.
    pub const MAX_CACHED_FONTS: usize = 128;
    const MAX_FONT_KEY_BYTES: usize = 512;

    /// M206 (A200-M30): insert under a cache budget —
    /// clear-when-full, oversized keys never retained.
    fn capped_font_insert<K: std::hash::Hash + Eq, V>(
        map: &mut HashMap<K, V>,
        key_len: usize,
        key: K,
        value: V,
    ) {
        if key_len > MAX_FONT_KEY_BYTES {
            return;
        }
        if map.len() >= MAX_CACHED_FONTS {
            map.clear();
        }
        map.insert(key, value);
    }

    /// Software rasterizer backed by tiny-skia + fontdue.
    pub struct TinySkiaRasterizer {
        /// How many text runs were skipped because no font could be
        /// resolved for their family/weight.
        pub missing_font_count: usize,
        /// How many runs recorded a font file that could not be
        /// loaded, and fell back to the family/weight-resolved
        /// font instead. Counted once per distinct unreadable
        /// path (the failure is cached).
        pub font_path_fallback_count: usize,
        /// How many indexed glyphs were skipped because the index
        /// did not fit in a `u16` or was at/above the font's glyph
        /// count (`rasterize_indexed` would panic on those).
        pub skipped_glyph_count: usize,
        /// M203 A200-H33: opacity groups rendered inline
        /// (opacity ignored) because the nesting-depth or
        /// live-layer-pixel cap was hit.
        pub capped_opacity_group_count: usize,
        /// M203 A200-H32: repeating-background draws truncated
        /// by the tile-draw cap.
        pub capped_background_tile_count: usize,
        /// Current opacity-group nesting depth / live layer
        /// pixels (H33 caps; reset per `rasterize`).
        opacity_depth: usize,
        live_opacity_layer_pixels: u64,
        fonts: HashMap<(String, u16), Option<std::sync::Arc<fontdue::Font>>>,
        /// Fonts loaded from an exact recorded file path
        /// (`TextRun::font_path`), keyed by path. `None` entries
        /// cache a failed load so it is counted only once.
        fonts_by_path: HashMap<String, Option<std::sync::Arc<fontdue::Font>>>,
        /// M206 (A200-M30): the system font database, loaded
        /// ONCE per rasterizer on first use. Before this,
        /// every font-cache miss rebuilt the database and
        /// re-scanned all system fonts (`load_system_fonts`
        /// per distinct family). Per-instance, no statics —
        /// the M41/M42 isolation shape is kept.
        #[cfg(feature = "real-text")]
        font_db: Option<std::sync::Arc<fontdb::Database>>,
    }

    impl Default for TinySkiaRasterizer {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TinySkiaRasterizer {
        pub fn new() -> Self {
            TinySkiaRasterizer {
                missing_font_count: 0,
                font_path_fallback_count: 0,
                skipped_glyph_count: 0,
                capped_opacity_group_count: 0,
                capped_background_tile_count: 0,
                opacity_depth: 0,
                live_opacity_layer_pixels: 0,
                fonts: HashMap::new(),
                fonts_by_path: HashMap::new(),
                #[cfg(feature = "real-text")]
                font_db: None,
            }
        }

        /// M206 (A200-M30): lazily load the system font
        /// database once for this rasterizer.
        #[cfg(feature = "real-text")]
        fn font_db(&mut self) -> std::sync::Arc<fontdb::Database> {
            if let Some(db) = &self.font_db {
                return db.clone();
            }
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            let db = std::sync::Arc::new(db);
            self.font_db = Some(db.clone());
            db
        }

        fn font_for(&mut self, family: &str, weight: u16) -> Option<std::sync::Arc<fontdue::Font>> {
            let key = (family.to_string(), weight);
            if let Some(f) = self.fonts.get(&key) {
                return f.clone();
            }
            let loaded = self.resolve_font_bytes(family, weight)
                .and_then(|bytes| fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok())
                .map(std::sync::Arc::new);
            if loaded.is_none() {
                self.missing_font_count += 1;
            }
            // M206 A200-M30: cache budget (see MAX_CACHED_FONTS).
            capped_font_insert(&mut self.fonts, family.len(), key, loaded.clone());
            loaded
        }

        /// Load the exact font file recorded by the shaper for a
        /// run. Returns `None` (and counts one fallback) when the
        /// file cannot be read or parsed; the caller then falls
        /// back to [`Self::font_for`]. Failures are cached per path
        /// so a bad path is counted once, not once per run.
        fn font_for_path(&mut self, path: &str) -> Option<std::sync::Arc<fontdue::Font>> {
            if let Some(f) = self.fonts_by_path.get(path) {
                return f.clone();
            }
            let loaded = std::fs::read(path)
                .ok()
                .and_then(|bytes| {
                    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
                })
                .map(std::sync::Arc::new);
            if loaded.is_none() {
                self.font_path_fallback_count += 1;
            }
            // M206 A200-M30: cache budget (see MAX_CACHED_FONTS).
            capped_font_insert(
                &mut self.fonts_by_path,
                path.len(),
                path.to_string(),
                loaded.clone(),
            );
            loaded
        }
    }

    impl TinySkiaRasterizer {
        /// Resolve font bytes for a family/weight. With
        /// `real-text`, the rasterizer's cached fontdb
        /// resolves the family (M206 A200-M30: loaded once,
        /// not per miss); otherwise well-known system paths
        /// are tried (DejaVu, then Liberation).
        fn resolve_font_bytes(&mut self, family: &str, weight: u16) -> Option<Vec<u8>> {
            #[cfg(feature = "real-text")]
            {
                let db = self.font_db();
                let query = fontdb::Query {
                    families: &[fontdb::Family::Name(family)],
                    weight: fontdb::Weight(weight),
                    ..Default::default()
                };
                if let Some(id) = db.query(&query) {
                    if let Some(info) = db.face(id) {
                        match &info.source {
                            fontdb::Source::Binary(data) => {
                                return Some(data.as_ref().as_ref().to_vec());
                            }
                            fontdb::Source::File(path) => {
                                if let Ok(bytes) = std::fs::read(path) {
                                    return Some(bytes);
                                }
                            }
                            fontdb::Source::SharedFile(_, data) => {
                                return Some(data.as_ref().as_ref().to_vec());
                            }
                        }
                    }
                }
            }
            let lower = family.to_ascii_lowercase();
            let bold = weight >= 600;
            let mut candidates: Vec<String> = Vec::new();
            let pick = |regular: &str, bold_path: &str| -> String {
                if bold { bold_path.to_string() } else { regular.to_string() }
            };
            if lower.contains("mono") {
                candidates.push(pick(
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                ));
            } else if lower.contains("serif") {
                candidates.push(pick(
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                ));
            } else {
                // sans-serif, "DejaVu Sans", and anything unknown fall
                // back to DejaVu Sans (the most complete system font).
                candidates.push(pick(
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                ));
                candidates.push(pick(
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                ));
            }
            candidates.into_iter().find_map(|p| std::fs::read(p).ok())
        }
    }

    fn sk_color(c: PaintColor) -> Color {
        Color::from_rgba8(c.r, c.g, c.b, c.a)
    }

    fn solid_paint(c: PaintColor) -> Paint<'static> {
        Paint {
            shader: Shader::SolidColor(sk_color(c)),
            blend_mode: BlendMode::SourceOver,
            anti_alias: true,
            force_hq_pipeline: false,
        }
    }

    /// Rounded-rect path (cubic beziers, kappa approximation).
    /// Falls back to a plain rect when all radii are zero.
    fn rounded_rect_path(rect: LayoutRect, radii: CornerRadii) -> Option<tiny_skia::Path> {
        let mut b = PathBuilder::new();
        if radii.is_zero() {
            let r = SkRect::from_xywh(rect.x, rect.y, rect.width, rect.height)?;
            b.push_rect(r);
            return b.finish();
        }
        let x = rect.x;
        let y = rect.y;
        let w = rect.width;
        let h = rect.height;
        let tl = radii.top_left;
        let tr = radii.top_right;
        let br = radii.bottom_right;
        let bl = radii.bottom_left;
        // kappa = 4/3 * tan(pi/8) for a quarter-circle bezier.
        const K: f32 = 0.552_284_75;
        b.move_to(x + tl, y);
        b.line_to(x + w - tr, y);
        b.cubic_to(x + w - tr + tr * K, y, x + w, y + tr - tr * K, x + w, y + tr);
        b.line_to(x + w, y + h - br);
        b.cubic_to(x + w, y + h - br + br * K, x + w - br + br * K, y + h, x + w - br, y + h);
        b.line_to(x + bl, y + h);
        b.cubic_to(x + bl - bl * K, y + h, x, y + h - bl + bl * K, x, y + h - bl);
        b.line_to(x, y + tl);
        b.cubic_to(x, y + tl - tl * K, x + tl - tl * K, y, x + tl, y);
        b.close();
        b.finish()
    }

    fn rect_path(rect: LayoutRect) -> Option<tiny_skia::Path> {
        let mut b = PathBuilder::new();
        let r = SkRect::from_xywh(rect.x, rect.y, rect.width, rect.height)?;
        b.push_rect(r);
        b.finish()
    }

    /// Rendering state carried through a run of items.
    #[derive(Clone)]
    struct State {
        /// Transform stack (bottom = identity). PushTransform
        /// pushes the composition of the current top with the new
        /// transform; PopTransform restores the previous one.
        transforms: Vec<SkTransform>,
        /// Clip stack; each entry is the CUMULATIVE intersection
        /// of all clips up to that point, so `mask()` is O(1)
        /// however deep the nesting (M203 H33: the old per-draw
        /// intersection over every pushed clip was quadratic in
        /// nesting depth). Intersection is associative, so the
        /// resulting mask is identical.
        clips: Vec<LayoutRect>,
    }

    fn intersect_rect(a: LayoutRect, b: LayoutRect) -> LayoutRect {
        let x = a.x.max(b.x);
        let y = a.y.max(b.y);
        let right = (a.x + a.width).min(b.x + b.width);
        let bottom = (a.y + a.height).min(b.y + b.height);
        LayoutRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    impl State {
        fn new() -> Self {
            State {
                transforms: vec![SkTransform::identity()],
                clips: Vec::new(),
            }
        }

        fn transform(&self) -> SkTransform {
            *self.transforms.last().unwrap_or(&SkTransform::identity())
        }

        fn push_transform(&mut self, t: SkTransform) {
            let composed = self.transform().pre_concat(t);
            self.transforms.push(composed);
        }

        fn pop_transform(&mut self) {
            if self.transforms.len() > 1 {
                self.transforms.pop();
            }
        }

        fn push_clip(&mut self, rect: LayoutRect) {
            let cumulative = match self.clips.last() {
                Some(&acc) => intersect_rect(acc, rect),
                None => rect,
            };
            self.clips.push(cumulative);
        }

        fn pop_clip(&mut self) {
            self.clips.pop();
        }

        /// Current cumulative clip rect, if any clip is pushed.
        fn clip_rect(&self) -> Option<LayoutRect> {
            self.clips.last().copied()
        }

        /// Current clip mask (the cumulative clip intersection,
        /// transformed by the current transform's bounding box —
        /// an approximation when a transform is active).
        fn mask(&self, width: u32, height: u32) -> Option<Mask> {
            let rect = self.clip_rect()?;
            if rect.width <= 0.0 || rect.height <= 0.0 {
                // Empty clip: mask everything out.
                return Mask::new(width, height);
            }
            // Transform the rect corners and take the bounding box.
            let t = self.transform();
            let corners = [
                (rect.x, rect.y),
                (rect.x + rect.width, rect.y),
                (rect.x, rect.y + rect.height),
                (rect.x + rect.width, rect.y + rect.height),
            ];
            let (mut x0, mut y0, mut x1, mut y1) =
                (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            for (cx, cy) in corners {
                let mut p = tiny_skia::Point::from((cx, cy));
                t.map_point(&mut p);
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
            let path = rect_path(LayoutRect::new(x0, y0, x1 - x0, y1 - y0))?;
            let mut mask = Mask::new(width, height)?;
            mask.fill_path(&path, FillRule::EvenOdd, true, SkTransform::identity());
            Some(mask)
        }
    }

    impl Rasterizer for TinySkiaRasterizer {
        fn rasterize(&mut self, list: &DisplayList) -> Pixmap {
            // H34: a display list sized like 100k×100k content
            // gets a capped raster, not an OOM/panic.
            let (width, height) = capped_pixmap_size(
                (list.size.width.ceil() as u32).max(1),
                (list.size.height.ceil() as u32).max(1),
            );
            self.opacity_depth = 0;
            self.live_opacity_layer_pixels = 0;
            let Some(mut target) = SkPixmap::new(width, height) else {
                return Pixmap::new(width, height);
            };
            let state = State::new();
            self.render_range(&list.items, &mut target, state);
            // Convert premultiplied pixels back to straight RGBA.
            let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for px in target.pixels() {
                let c = px.demultiply();
                rgba.push(c.red());
                rgba.push(c.green());
                rgba.push(c.blue());
                rgba.push(c.alpha());
            }
            Pixmap {
                width,
                height,
                rgba,
            }
        }
    }

    impl TinySkiaRasterizer {
        fn render_range(
            &mut self,
            items: &[DisplayItem],
            target: &mut SkPixmap,
            mut state: State,
        ) {
            let width = target.width();
            let height = target.height();
            let mut i = 0;
            while i < items.len() {
                match &items[i] {
                    DisplayItem::Background { rect, color, radii } => {
                        if !color.is_transparent() {
                            let paint = solid_paint(*color);
                            if radii.is_zero() {
                                if let Some(r) = SkRect::from_xywh(
                                    rect.x.round(),
                                    rect.y.round(),
                                    rect.width.round().max(0.0),
                                    rect.height.round().max(0.0),
                                ) {
                                    let mask = state.mask(width, height);
                                    target.fill_rect(r, &paint, state.transform(), mask.as_ref());
                                }
                            } else if let Some(path) = rounded_rect_path(*rect, *radii) {
                                let mask = state.mask(width, height);
                                target.fill_path(
                                    &path,
                                    &paint,
                                    FillRule::EvenOdd,
                                    state.transform(),
                                    mask.as_ref(),
                                );
                            }
                        }
                    }
                    DisplayItem::Border {
                        rect,
                        width: bw,
                        style,
                        color,
                        radii,
                    } => {
                        // M4 draws every border style solid (the
                        // display list records the real style).
                        let _ = style;
                        if *bw > 0.0 {
                            // Stroke centred on a path inset by half
                            // the width so the border stays inside
                            // the border box.
                            let inset = *bw / 2.0;
                            let inner = LayoutRect::new(
                                rect.x + inset,
                                rect.y + inset,
                                (rect.width - 2.0 * inset).max(0.0),
                                (rect.height - 2.0 * inset).max(0.0),
                            );
                            if let Some(path) = rounded_rect_path(inner, *radii) {
                                let paint = solid_paint(*color);
                                let stroke = Stroke {
                                    width: *bw,
                                    ..Default::default()
                                };
                                let mask = state.mask(width, height);
                                target.stroke_path(
                                    &path,
                                    &paint,
                                    &stroke,
                                    state.transform(),
                                    mask.as_ref(),
                                );
                            }
                        }
                    }
                    DisplayItem::BoxShadow {
                        rect,
                        shadow,
                        radii,
                    } => {
                        if !shadow.inset {
                            self.draw_box_shadow(target, &state, *rect, shadow, *radii);
                        }
                        // Inset shadows: recorded, skipped (no
                        // inner-shadow support in M4).
                    }
                    DisplayItem::Text { run, .. } => {
                        self.draw_text(target, &state, run);
                    }
                    DisplayItem::ImagePlaceholder { rect, .. } => {
                        // Solid #30363D rect: visibly a placeholder,
                        // never mistaken for decoded image content.
                        let paint = solid_paint(PaintColor::new(0x30, 0x36, 0x3D, 255));
                        if let Some(r) = SkRect::from_xywh(
                            rect.x.round(),
                            rect.y.round(),
                            rect.width.round().max(0.0),
                            rect.height.round().max(0.0),
                        ) {
                            let mask = state.mask(width, height);
                            target.fill_rect(r, &paint, state.transform(), mask.as_ref());
                        }
                    }
                    DisplayItem::Image {
                        rect,
                        image,
                        repeat,
                    } => {
                        self.draw_image(target, &mut state, *rect, image, *repeat, width, height);
                    }
                    DisplayItem::PushClip { rect } => {
                        state.push_clip(*rect);
                    }
                    DisplayItem::PopClip => {
                        state.pop_clip();
                    }
                    DisplayItem::PushOpacity { opacity } => {
                        // Render the group into a transparent layer,
                        // then composite it with the group opacity.
                        // H33: past the depth / live-pixel caps the
                        // group renders inline (opacity ignored,
                        // counted) — the items are then processed
                        // by this same loop and the matching
                        // PopOpacity is a no-op, so no layer is
                        // allocated and recursion stays bounded.
                        // (Checking the cap before `find_matching_pop`
                        // also keeps deep nesting linear, not O(n²).)
                        let layer_pixels = (width as u64) * (height as u64);
                        let capped = self.opacity_depth >= MAX_OPACITY_DEPTH
                            || self.live_opacity_layer_pixels + layer_pixels
                                > MAX_LIVE_OPACITY_LAYER_PIXELS;
                        if capped {
                            self.capped_opacity_group_count += 1;
                        } else if let Some(end) = find_matching_pop(items, i, true) {
                            if let Some(mut layer) = SkPixmap::new(width, height) {
                                self.opacity_depth += 1;
                                self.live_opacity_layer_pixels += layer_pixels;
                                self.render_range(&items[i + 1..end], &mut layer, state.clone());
                                self.opacity_depth -= 1;
                                self.live_opacity_layer_pixels -= layer_pixels;
                                let paint = PixmapPaint {
                                    opacity: *opacity,
                                    blend_mode: BlendMode::SourceOver,
                                    quality: FilterQuality::Nearest,
                                };
                                let mask = state.mask(width, height);
                                target.draw_pixmap(
                                    0,
                                    0,
                                    layer.as_ref(),
                                    &paint,
                                    SkTransform::identity(),
                                    mask.as_ref(),
                                );
                                i = end;
                            } else {
                                self.capped_opacity_group_count += 1;
                            }
                        }
                    }
                    DisplayItem::PopOpacity => {
                        // Handled by the PushOpacity branch above.
                    }
                    DisplayItem::PushTransform { transform } => {
                        let sk = SkTransform::from_row(
                            transform.a,
                            transform.b,
                            transform.c,
                            transform.d,
                            transform.e,
                            transform.f,
                        );
                        state.push_transform(sk);
                    }
                    DisplayItem::PopTransform => {
                        state.pop_transform();
                    }
                }
                i += 1;
            }
        }

        /// Outer box shadow: solid offset rect (tiny-skia 0.11 has
        /// no blur filter — the blur value is recorded in the
        /// display list but NOT applied here).
        fn draw_box_shadow(
            &mut self,
            target: &mut SkPixmap,
            state: &State,
            rect: LayoutRect,
            shadow: &Shadow,
            radii: CornerRadii,
        ) {
            let r = LayoutRect::new(
                rect.x + shadow.offset_x - shadow.spread,
                rect.y + shadow.offset_y - shadow.spread,
                rect.width + 2.0 * shadow.spread,
                rect.height + 2.0 * shadow.spread,
            );
            if r.width <= 0.0 || r.height <= 0.0 {
                return;
            }
            let paint = solid_paint(shadow.color);
            if let Some(path) = rounded_rect_path(r, radii) {
                let mask = state.mask(target.width(), target.height());
                target.fill_path(
                    &path,
                    &paint,
                    FillRule::EvenOdd,
                    state.transform(),
                    mask.as_ref(),
                );
            }
        }

        /// Draw a decoded image (M8). `<img>` (`repeat: false`) is
        /// scaled to `rect`; `background-image` (`repeat: true`)
        /// tiles at natural size from the rect's top-left, with
        /// overhanging tiles clipped to the rect. The pixmap is
        /// rebuilt from the decoded RGBA on every rasterization —
        /// no pixmap cache yet (see PAINT_EVALUATION.md §11).
        fn draw_image(
            &mut self,
            target: &mut SkPixmap,
            state: &mut State,
            rect: LayoutRect,
            image: &DecodedImage,
            repeat: bool,
            width: u32,
            height: u32,
        ) {
            if image.width == 0
                || image.height == 0
                || rect.width <= 0.0
                || rect.height <= 0.0
            {
                return;
            }
            let Some(size) = tiny_skia::IntSize::from_wh(image.width, image.height) else {
                return;
            };
            let Some(pixmap) = SkPixmap::from_vec(image.rgba.clone(), size) else {
                return;
            };
            let paint = PixmapPaint {
                opacity: 1.0,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            if !repeat {
                // Scale the whole image to the layout box.
                let sx = rect.width / image.width as f32;
                let sy = rect.height / image.height as f32;
                let local = SkTransform::from_row(sx, 0.0, 0.0, sy, rect.x, rect.y);
                let transform = state.transform().pre_concat(local);
                let mask = state.mask(width, height);
                target.draw_pixmap(0, 0, pixmap.as_ref(), &paint, transform, mask.as_ref());
                return;
            }
            // Tile at natural size, clipped to the rect.
            // M203 A200-H32: the old loop iterated every tile of
            // the rect (a 1×1 image over a 100k×100k rect is
            // 10^10 iterations, each rebuilding a full-size clip
            // mask). Now: the mask is built once, tiles outside
            // the visible region (clip ∩ inverse-transformed
            // target) are culled by range arithmetic, an
            // integer-aligned tiny tile is pre-tiled into a
            // ≤512×512 pattern block drawn per block, and a hard
            // draw cap backstops the rest (counted, truncated).
            state.push_clip(rect);
            let mask = state.mask(width, height);
            if let Some(vis) = visible_local_rect(state, width, height) {
                let (iw, ih) = (image.width as f32, image.height as f32);
                let (col0, col1) = tile_range(vis.x, vis.x + vis.width, rect.x, iw, rect.width);
                let (row0, row1) = tile_range(vis.y, vis.y + vis.height, rect.y, ih, rect.height);
                let visible_tiles =
                    ((col1 - col0) as u64).saturating_mul((row1 - row0) as u64);
                let t = state.transform();
                // Pattern blocks are pixel-identical to per-tile
                // draws only when device pixels land exactly on
                // texel centres: unit scale, no skew, integer
                // total translation. Otherwise keep per-tile
                // draws (with culling + cap).
                let integer_aligned = t.sx == 1.0
                    && t.sy == 1.0
                    && t.kx == 0.0
                    && t.ky == 0.0
                    && (t.tx + rect.x).fract() == 0.0
                    && (t.ty + rect.y).fract() == 0.0;
                let pattern = if integer_aligned
                    && visible_tiles > 4096
                    && image.width <= 512
                    && image.height <= 512
                {
                    pattern_block(image)
                } else {
                    None
                };
                match pattern {
                    Some(block) => {
                        let (bw, bh) = (block.width() as f32, block.height() as f32);
                        let (bc0, bc1) =
                            tile_range(vis.x, vis.x + vis.width, rect.x, bw, rect.width);
                        let (br0, br1) =
                            tile_range(vis.y, vis.y + vis.height, rect.y, bh, rect.height);
                        for row in br0..br1 {
                            for col in bc0..bc1 {
                                let local = SkTransform::from_translate(
                                    rect.x + col as f32 * bw,
                                    rect.y + row as f32 * bh,
                                );
                                let transform = t.pre_concat(local);
                                target.draw_pixmap(
                                    0,
                                    0,
                                    block.as_ref(),
                                    &paint,
                                    transform,
                                    mask.as_ref(),
                                );
                            }
                        }
                    }
                    None => {
                        let mut drawn: u64 = 0;
                        'tiles: for row in row0..row1 {
                            for col in col0..col1 {
                                if drawn >= MAX_BACKGROUND_TILE_DRAWS {
                                    self.capped_background_tile_count += 1;
                                    break 'tiles;
                                }
                                let local = SkTransform::from_translate(
                                    rect.x + col as f32 * iw,
                                    rect.y + row as f32 * ih,
                                );
                                let transform = t.pre_concat(local);
                                target.draw_pixmap(
                                    0,
                                    0,
                                    pixmap.as_ref(),
                                    &paint,
                                    transform,
                                    mask.as_ref(),
                                );
                                drawn += 1;
                            }
                        }
                    }
                }
            }
            state.pop_clip();
        }

        /// Draw one text run. Each glyph is rasterized according
        /// to its origin: code points with `font.rasterize`, font
        /// indices with `font.rasterize_indexed` on the exact font
        /// file recorded in the run (falling back to the
        /// family/weight-resolved font, counted, when that file
        /// cannot be loaded). Out-of-range indices are skipped and
        /// counted, never truncated and never passed to
        /// `rasterize_indexed` (which indexes the glyph table
        /// directly and would panic).
        fn draw_text(&mut self, target: &mut SkPixmap, state: &State, run: &TextRun) {
            if run.glyphs.is_empty() || run.font_size <= 0.0 {
                return;
            }
            let font = match &run.font_path {
                Some(path) => match self.font_for_path(path) {
                    Some(f) => Some(f),
                    None => self.font_for(&run.font_family, run.font_weight),
                },
                None => self.font_for(&run.font_family, run.font_weight),
            };
            let Some(font) = font else {
                return;
            };
            let width = target.width();
            let height = target.height();
            for g in &run.glyphs {
                let (metrics, bitmap) = match g.glyph_id {
                    GlyphId::CodePoint(ch) => font.rasterize(ch, run.font_size),
                    GlyphId::Index(i) => {
                        if i > u16::MAX as u32 || (i as u16) >= font.glyph_count() {
                            self.skipped_glyph_count += 1;
                            continue;
                        }
                        font.rasterize_indexed(i as u16, run.font_size)
                    }
                };
                if metrics.width == 0 || metrics.height == 0 || bitmap.is_empty() {
                    continue;
                }
                // Bitmap top-left: x = origin_x + xmin,
                // y = baseline - ymin - height (fontdue convention).
                let bx = (g.x + metrics.xmin as f32).round() as i32;
                let by = (g.y - metrics.ymin as f32 - metrics.height as f32).round() as i32;
                let gw = metrics.width as usize;
                let gh = metrics.height as usize;
                let Some(mut glyph_px) = SkPixmap::new(gw as u32, gh as u32) else {
                    continue;
                };
                {
                    let pixels = glyph_px.pixels_mut();
                    for (i, &coverage) in bitmap.iter().enumerate() {
                        if i >= pixels.len() {
                            break;
                        }
                        // Premultiply the run colour by coverage.
                        let a = (coverage as u16 * run.color.a as u16 / 255) as u8;
                        // M200 A200-H31: premultiply rgb by alpha.
                        let pm = |c: u8| (c as u16 * a as u16 / 255) as u8;
                        pixels[i] = tiny_skia::PremultipliedColorU8::from_rgba(
                            pm(run.color.r),
                            pm(run.color.g),
                            pm(run.color.b),
                            a,
                        )
                        .unwrap_or(tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
                    }
                }
                let mask = state.mask(width, height);
                target.draw_pixmap(
                    bx,
                    by,
                    glyph_px.as_ref(),
                    &PixmapPaint::default(),
                    state.transform(),
                    mask.as_ref(),
                );
            }
        }
    }

    /// Visible region in local (pre-transform) coordinates: the
    /// cumulative clip intersected with the target rect mapped
    /// through the inverse transform (expanded 2px for filter
    /// bleed). `None` when nothing can be visible. A singular
    /// transform has no inverse; the clip alone bounds the
    /// region and the tile-draw cap backstops the loop.
    fn visible_local_rect(state: &State, width: u32, height: u32) -> Option<LayoutRect> {
        let mut vis = state.clip_rect()?;
        if let Some(inv) = state.transform().invert() {
            let corners = [
                (0.0, 0.0),
                (width as f32, 0.0),
                (0.0, height as f32),
                (width as f32, height as f32),
            ];
            let (mut x0, mut y0, mut x1, mut y1) =
                (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            for (cx, cy) in corners {
                let mut pt = tiny_skia::Point::from((cx, cy));
                inv.map_point(&mut pt);
                x0 = x0.min(pt.x);
                y0 = y0.min(pt.y);
                x1 = x1.max(pt.x);
                y1 = y1.max(pt.y);
            }
            if x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() {
                let target_local =
                    LayoutRect::new(x0 - 2.0, y0 - 2.0, (x1 - x0) + 4.0, (y1 - y0) + 4.0);
                vis = intersect_rect(vis, target_local);
            }
        }
        if vis.width <= 0.0 || vis.height <= 0.0 {
            None
        } else {
            Some(vis)
        }
    }

    /// Tile index range `[start, end)` along one axis covering
    /// the visible span `[vis_min, vis_max)`, for tiles of
    /// `tile` px starting at `origin` over a rect of `extent` px.
    fn tile_range(vis_min: f32, vis_max: f32, origin: f32, tile: f32, extent: f32) -> (u32, u32) {
        let total = (extent / tile).ceil().max(0.0);
        let start = ((vis_min - origin) / tile).floor().clamp(0.0, total);
        let end = ((vis_max - origin) / tile).ceil().clamp(start, total);
        (start as u32, end as u32)
    }

    /// Pre-tile a small image into a ≤512×512 pattern block by
    /// repeating its rows (memcpy, no per-tile draws). The
    /// caller guarantees integer alignment, under which drawing
    /// blocks is pixel-identical to drawing every tile.
    fn pattern_block(image: &DecodedImage) -> Option<SkPixmap> {
        let reps_x = (512 / image.width).max(1);
        let reps_y = (512 / image.height).max(1);
        let (bw, bh) = (image.width * reps_x, image.height * reps_y);
        let src_row = (image.width * 4) as usize;
        if image.rgba.len() != src_row * image.height as usize {
            return None;
        }
        let dst_row = (bw * 4) as usize;
        let mut data = vec![0u8; dst_row * bh as usize];
        for y in 0..bh as usize {
            let sy = y % image.height as usize;
            let src = &image.rgba[sy * src_row..(sy + 1) * src_row];
            for r in 0..reps_x as usize {
                let off = y * dst_row + r * src_row;
                data[off..off + src_row].copy_from_slice(src);
            }
        }
        let size = tiny_skia::IntSize::from_wh(bw, bh)?;
        SkPixmap::from_vec(data, size)
    }

    /// Find the index of the Pop* matching the Push* at `start`
    /// (depth-counted so nested groups pair correctly).
    fn find_matching_pop(items: &[DisplayItem], start: usize, opacity: bool) -> Option<usize> {
        let mut depth = 0usize;
        for (j, item) in items.iter().enumerate().skip(start) {
            match item {
                DisplayItem::PushOpacity { .. } if opacity => depth += 1,
                DisplayItem::PopOpacity if opacity => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j);
                    }
                }
                DisplayItem::PushTransform { .. } if !opacity => depth += 1,
                DisplayItem::PopTransform if !opacity => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j);
                    }
                }
                _ => {}
            }
        }
        None
    }
    #[cfg(test)]
    mod cap_tests {
        use super::*;
        use std::rc::Rc;
        use veyra_layout::LayoutSize;
        use crate::display::{CornerRadii, DisplayList};

        fn bg_list(items: Vec<DisplayItem>, w: f32, h: f32) -> DisplayList {
            DisplayList { items, size: LayoutSize::new(w, h) }
        }

        fn red_bg(x: f32, y: f32, w: f32, h: f32) -> DisplayItem {
            DisplayItem::Background {
                rect: LayoutRect::new(x, y, w, h),
                color: PaintColor::new(255, 0, 0, 255),
                radii: CornerRadii::ZERO,
            }
        }

        // M203 A200-H32: 1x1 repeat over a 100k x 100k rect is
        // culled + pattern-tiled, not 10^10 tile draws; the
        // visible result is the solid tile colour.
        #[test]
        fn background_repeat_huge_rect_is_culled_and_patterned() {
            let img = Rc::new(DecodedImage { width: 1, height: 1, rgba: vec![255, 0, 0, 255] });
            let list = bg_list(
                vec![DisplayItem::Image {
                    rect: LayoutRect::new(0.0, 0.0, 100_000.0, 100_000.0),
                    image: img,
                    repeat: true,
                }],
                800.0,
                600.0,
            );
            let mut r = TinySkiaRasterizer::new();
            let px = r.rasterize(&list);
            assert_eq!(px.pixel(0, 0), Some(PaintColor::new(255, 0, 0, 255)));
            assert_eq!(px.pixel(799, 599), Some(PaintColor::new(255, 0, 0, 255)));
            assert_eq!(r.capped_background_tile_count, 0);
        }

        // Pattern phase is preserved: a 2x2 checkerboard tiled
        // over a large rect keeps its parity at sampled pixels.
        #[test]
        fn background_repeat_pattern_keeps_phase() {
            let (r, g) = ([255u8, 0, 0, 255], [0u8, 255, 0, 255]);
            let mut rgba = Vec::new();
            rgba.extend_from_slice(&r); rgba.extend_from_slice(&g);
            rgba.extend_from_slice(&g); rgba.extend_from_slice(&r);
            let img = Rc::new(DecodedImage { width: 2, height: 2, rgba });
            let list = bg_list(
                vec![DisplayItem::Image {
                    rect: LayoutRect::new(0.0, 0.0, 50_000.0, 50_000.0),
                    image: img,
                    repeat: true,
                }],
                200.0,
                200.0,
            );
            let mut rz = TinySkiaRasterizer::new();
            let px = rz.rasterize(&list);
            assert_eq!(px.pixel(100, 100).unwrap().r, 255);
            assert_eq!(px.pixel(101, 100).unwrap().g, 255);
            assert_eq!(px.pixel(101, 101).unwrap().r, 255);
        }

        // M203 A200-H33: 5000 nested opacity groups allocate at
        // most MAX_OPACITY_DEPTH layers; the rest render inline
        // (counted) instead of recursing / OOM.
        #[test]
        fn nested_opacity_is_capped_not_crashing() {
            let mut items = vec![DisplayItem::PushOpacity { opacity: 0.99 }; 5000];
            items.push(red_bg(0.0, 0.0, 64.0, 64.0));
            items.extend(vec![DisplayItem::PopOpacity; 5000]);
            let list = bg_list(items, 64.0, 64.0);
            let mut r = TinySkiaRasterizer::new();
            let px = r.rasterize(&list);
            assert_eq!(r.capped_opacity_group_count, 5000 - MAX_OPACITY_DEPTH);
            let c = px.pixel(32, 32).unwrap();
            assert!(c.r > 250 && c.a > 200, "16 layers of 0.99 red ~= 0.85 alpha red: {c:?}");
        }


        // M206 A200-M30: font caches cap instead of growing
        // without bound on bogus families/paths; huge keys
        // are never retained. (Helper-level: filling via
        // font_for would parse a fallback font per bogus
        // family — minutes in a debug test.)
        #[test]
        fn font_caches_are_capped() {
            let mut map: HashMap<String, usize> = HashMap::new();
            for i in 0..MAX_CACHED_FONTS + 72 {
                let key = format!("Bogus Family {i}");
                capped_font_insert(&mut map, key.len(), key, i);
                assert!(map.len() <= MAX_CACHED_FONTS);
            }
            let before = map.len();
            let huge = "x".repeat(4096);
            capped_font_insert(&mut map, huge.len(), huge, 0);
            assert_eq!(map.len(), before);
            // Wired into the rasterizer: failed paths cache
            // under the same budget, huge paths do not stick.
            let mut r = TinySkiaRasterizer::new();
            for i in 0..MAX_CACHED_FONTS + 72 {
                let _ = r.font_for_path(&format!("/nonexistent/font-{i}.ttf"));
            }
            assert!(r.fonts_by_path.len() <= MAX_CACHED_FONTS);
            let before = r.fonts_by_path.len();
            let _ = r.font_for_path(&"x".repeat(4096));
            assert_eq!(r.fonts_by_path.len(), before);
        }

        // M203 A200-H34: raster sizes are capped, never OOM.
        #[test]
        fn pixmap_size_is_capped() {
            assert_eq!(capped_pixmap_size(800, 600), (800, 600));
            let (w, h) = capped_pixmap_size(100_000, 100_000);
            assert!(w <= MAX_PIXMAP_DIM && h <= MAX_PIXMAP_DIM);
            assert!((w as u64) * (h as u64) <= MAX_PIXMAP_PIXELS);
            let px = Pixmap::new(100_000, 100_000);
            assert_eq!((px.width, px.height), (w, h));
            let list = bg_list(vec![red_bg(0.0, 0.0, 100_000.0, 100_000.0)], 100_000.0, 100_000.0);
            let mut r = TinySkiaRasterizer::new();
            let out = r.rasterize(&list);
            assert_eq!((out.width, out.height), (w, h));
            assert_eq!(out.pixel(0, 0), Some(PaintColor::new(255, 0, 0, 255)));
        }
    }

}

#[cfg(feature = "skia")]
pub use skia_impl::TinySkiaRasterizer;
