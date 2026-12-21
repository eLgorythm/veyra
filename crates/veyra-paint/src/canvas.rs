//! Canvas 2d drawing surface (M85, Tier 1).
//!
//! [`CanvasSurface`] owns one canvas element's offscreen bitmap
//! (a tiny-skia pixmap) plus the 2d drawing state: the current
//! transform matrix, fill/stroke colours, the current path, and
//! the save/restore stack. It knows NOTHING about JS — the
//! binding in `veyra-js` (`canvas_bindings.rs`) is a thin wrapper
//! that resolves colours through the CSS parser and forwards
//! calls here.
//!
//! Pixels are stored premultiplied inside tiny-skia; every read
//! back to the outside world (getImageData, PNG, the composited
//! `DecodedImage`) demultiplies, the same conversion the
//! `TinySkiaRasterizer` does at the end of `rasterize`.
//!
//! Size rules (HTML spec, plan §0.3): the bitmap size is the
//! `width`/`height` attributes, default 300×150. `ensure_size`
//! is the ONE resize path — the binding calls it before every
//! operation with the live attribute values, so a resize via the
//! IDL setters OR via `setAttribute` resets the bitmap and
//! clears the state, with no second code path. A 0×0 surface
//! holds no pixmap; every draw is a no-op and every read is
//! transparent black.
//!
//! A surface larger than [`MAX_PIXELS`] refuses to allocate
//! (a `RangeError` from the binding, not an OOM): the spec has
//! no cap, browsers cap by memory, and a Tier 1 surface must
//! not let one `canvas.width = 2**31` allocation kill the tab.
//! The cap is 2^24 pixels (64 MiB RGBA).

#[cfg(feature = "skia")]
use std::rc::Rc;

#[cfg(feature = "skia")]
use tiny_skia::{
    BlendMode, Color as SkColor, FillRule, Paint, PathBuilder, Pixmap as SkPixmap, Rect as SkRect,
    Shader, Stroke, Transform as SkTransform,
};

#[cfg(feature = "skia")]
use veyra_resource::DecodedImage;

#[cfg(feature = "skia")]
use crate::display::PaintColor;
#[cfg(feature = "skia")]
use crate::raster::{encode_png, Pixmap};

/// Maximum bitmap area (pixels) a Tier 1 canvas allocates.
pub const MAX_PIXELS: u64 = 1 << 24;

/// M206 (A200-M35): maximum pixels one `image_data` read
/// allocates (64 MiB RGBA, same budget as the bitmap
/// itself). The requested rect used to be allocated
/// unchecked — `getImageData(0, 0, 2**31, 2**31)` was an
/// allocation-overflow panic / OOM, not an error. Past
/// the cap [`CanvasSurface::image_data`] returns `None`
/// and the JS binding throws `RangeError`.
pub const MAX_IMAGE_DATA_PIXELS: u64 = MAX_PIXELS;

/// M206 (A200-M35): maximum segments in the current path.
/// A `lineTo` loop used to grow the path vec without
/// bound (~12 B/segment retained until `beginPath`).
/// 262144 segments (~3 MiB) is far beyond real drawings;
/// past it further segments are ignored and counted in
/// `capped_path_segments` (the path drawn is the prefix).
pub const MAX_PATH_SEGMENTS: usize = 262_144;

/// M206 (A200-M35): maximum `save()` stack depth. A
/// `save()` loop used to grow the stack without bound;
/// past 1024 further saves are ignored and counted in
/// `capped_saves` (restores then pop the real stack and
/// eventually no-op, the empty-stack spec behavior).
pub const MAX_SAVE_DEPTH: usize = 1024;

/// Default bitmap size (HTML spec §4.12.4).
pub const DEFAULT_WIDTH: u32 = 300;
pub const DEFAULT_HEIGHT: u32 = 150;

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy)]
enum PathSeg {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    Close,
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy)]
struct SavedState {
    transform: SkTransform,
    fill: PaintColor,
    stroke: PaintColor,
}

/// One canvas element's 2d surface.
#[cfg(feature = "skia")]
#[derive(Debug)]
pub struct CanvasSurface {
    /// `None` when the bitmap is 0×0 (no allocation, all draws
    /// no-op, all reads transparent).
    pixmap: Option<SkPixmap>,
    width: u32,
    height: u32,
    /// Current transform matrix (canvas CTM).
    transform: SkTransform,
    fill: PaintColor,
    stroke: PaintColor,
    path: Vec<PathSeg>,
    saved: Vec<SavedState>,
    /// M206 A200-M35: segments ignored past
    /// [`MAX_PATH_SEGMENTS`] / saves ignored past
    /// [`MAX_SAVE_DEPTH`] (cumulative diagnostics).
    capped_path_segments: usize,
    capped_saves: usize,
}

#[cfg(feature = "skia")]
impl CanvasSurface {
    /// A fresh blank surface. `width`/`height` of 0 yields a
    /// 0×0 surface (no pixmap). Sizes over [`MAX_PIXELS`] are
    /// refused (`None`) — the caller turns that into a
    /// `RangeError`; never allocate-and-panic here.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if (width as u64) * (height as u64) > MAX_PIXELS {
            return None;
        }
        let pixmap = if width == 0 || height == 0 {
            None
        } else {
            Some(SkPixmap::new(width, height).expect("canvas pixmap allocation"))
        };
        Some(CanvasSurface {
            pixmap,
            width,
            height,
            transform: SkTransform::identity(),
            fill: PaintColor::BLACK,
            stroke: PaintColor::BLACK,
            path: Vec::new(),
            saved: Vec::new(),
            capped_path_segments: 0,
            capped_saves: 0,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Resize to the live attribute size. A change blanks the
    /// bitmap AND clears the whole drawing state (transform,
    /// colours, path, save stack) — the HTML reset rule. A
    /// no-change call is a no-op (no state is lost).
    pub fn ensure_size(&mut self, width: u32, height: u32) -> bool {
        if width == self.width && height == self.height {
            return true;
        }
        if (width as u64) * (height as u64) > MAX_PIXELS {
            return false;
        }
        self.pixmap = if width == 0 || height == 0 {
            None
        } else {
            Some(SkPixmap::new(width, height).expect("canvas pixmap allocation"))
        };
        self.width = width;
        self.height = height;
        self.transform = SkTransform::identity();
        self.fill = PaintColor::BLACK;
        self.stroke = PaintColor::BLACK;
        self.path.clear();
        self.saved.clear();
        true
    }

    pub fn set_fill(&mut self, c: PaintColor) {
        self.fill = c;
    }

    pub fn set_stroke(&mut self, c: PaintColor) {
        self.stroke = c;
    }

    pub fn fill_color(&self) -> PaintColor {
        self.fill
    }

    pub fn stroke_color(&self) -> PaintColor {
        self.stroke
    }

    fn solid_paint(c: PaintColor) -> Paint<'static> {
        Paint {
            shader: Shader::SolidColor(SkColor::from_rgba8(c.r, c.g, c.b, c.a)),
            blend_mode: BlendMode::SourceOver,
            anti_alias: true,
            force_hq_pipeline: false,
        }
    }

    /// Normalise a rect: non-finite coords are ignored (spec);
    /// negative sizes flip the rect (spec); a degenerate rect
    /// draws nothing.
    fn norm_rect(x: f32, y: f32, w: f32, h: f32) -> Option<SkRect> {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return None;
        }
        let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        if w == 0.0 || h == 0.0 {
            return None;
        }
        SkRect::from_xywh(x, y, w, h)
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let Some(rect) = Self::norm_rect(x, y, w, h) else {
            return;
        };
        let Some(target) = self.pixmap.as_mut() else {
            return;
        };
        let paint = Self::solid_paint(self.fill);
        target.fill_rect(rect, &paint, self.transform, None);
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let Some(rect) = Self::norm_rect(x, y, w, h) else {
            return;
        };
        let Some(target) = self.pixmap.as_mut() else {
            return;
        };
        // Porter-Duff Clear erases the destination (spec:
        // clearRect sets pixels to transparent black).
        let paint = Paint {
            shader: Shader::SolidColor(SkColor::TRANSPARENT),
            blend_mode: BlendMode::Clear,
            anti_alias: true,
            force_hq_pipeline: false,
        };
        target.fill_rect(rect, &paint, self.transform, None);
    }

    pub fn begin_path(&mut self) {
        self.path.clear();
    }

    /// M206 A200-M35: one path-segment push under the
    /// [`MAX_PATH_SEGMENTS`] budget.
    fn push_seg(&mut self, seg: PathSeg) {
        if self.path.len() >= MAX_PATH_SEGMENTS {
            self.capped_path_segments += 1;
            return;
        }
        self.path.push(seg);
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.push_seg(PathSeg::MoveTo(x, y));
        }
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.push_seg(PathSeg::LineTo(x, y));
        }
    }

    pub fn close_path(&mut self) {
        self.push_seg(PathSeg::Close);
    }

    /// Current path length in segments (≤
    /// [`MAX_PATH_SEGMENTS`]).
    pub fn path_len(&self) -> usize {
        self.path.len()
    }

    /// Segments ignored past the path budget (M206).
    pub fn capped_path_segments(&self) -> usize {
        self.capped_path_segments
    }

    /// Saves ignored past the save-stack budget (M206).
    pub fn capped_saves(&self) -> usize {
        self.capped_saves
    }

    fn build_path(&self) -> Option<tiny_skia::Path> {
        if self.path.is_empty() {
            return None;
        }
        let mut b = PathBuilder::new();
        for seg in &self.path {
            match *seg {
                PathSeg::MoveTo(x, y) => b.move_to(x, y),
                PathSeg::LineTo(x, y) => b.line_to(x, y),
                PathSeg::Close => b.close(),
            }
        }
        b.finish()
    }

    /// Fill the current path with the fill colour (nonzero
    /// winding, the spec default). An empty path is a no-op.
    pub fn fill_path(&mut self) {
        let Some(path) = self.build_path() else {
            return;
        };
        let Some(target) = self.pixmap.as_mut() else {
            return;
        };
        let paint = Self::solid_paint(self.fill);
        target.fill_path(&path, &paint, FillRule::Winding, self.transform, None);
    }

    /// Stroke the current path with the stroke colour, 1px
    /// (Tier 1 has no `lineWidth`). An empty path is a no-op.
    pub fn stroke_path(&mut self) {
        let Some(path) = self.build_path() else {
            return;
        };
        let Some(target) = self.pixmap.as_mut() else {
            return;
        };
        let paint = Self::solid_paint(self.stroke);
        let stroke = Stroke {
            width: 1.0,
            ..Default::default()
        };
        target.stroke_path(&path, &paint, &stroke, self.transform, None);
    }

    pub fn save(&mut self) {
        // M206 A200-M35: save-stack budget.
        if self.saved.len() >= MAX_SAVE_DEPTH {
            self.capped_saves += 1;
            return;
        }
        self.saved.push(SavedState {
            transform: self.transform,
            fill: self.fill,
            stroke: self.stroke,
        });
    }

    /// Restore the top of the stack; an empty stack is a no-op
    /// (spec). The current path is NOT part of the saved state.
    pub fn restore(&mut self) {
        if let Some(s) = self.saved.pop() {
            self.transform = s.transform;
            self.fill = s.fill;
            self.stroke = s.stroke;
        }
    }

    /// Canvas transforms post-multiply the CTM: a new transform
    /// applies in the current (local) space first, then the old
    /// CTM — in tiny-skia terms `pre_concat` (`concat(self,
    /// other)` = self ∘ other, other applied first).
    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx.is_finite() && sy.is_finite() {
            self.transform = self.transform.pre_concat(SkTransform::from_scale(sx, sy));
        }
    }

    pub fn translate(&mut self, tx: f32, ty: f32) {
        if tx.is_finite() && ty.is_finite() {
            self.transform = self
                .transform
                .pre_concat(SkTransform::from_translate(tx, ty));
        }
    }

    /// `rotate` takes radians (canvas); tiny-skia takes degrees.
    pub fn rotate(&mut self, angle_rad: f32) {
        if angle_rad.is_finite() {
            self.transform = self
                .transform
                .pre_concat(SkTransform::from_rotate(angle_rad.to_degrees()));
        }
    }

    /// One pixel as straight RGBA (`None` outside the bitmap).
    pub fn pixel(&self, x: u32, y: u32) -> Option<PaintColor> {
        let target = self.pixmap.as_ref()?;
        if x >= self.width || y >= self.height {
            return None;
        }
        let px = target.pixel(x, y)?;
        let c = px.demultiply();
        Some(PaintColor::new(c.red(), c.green(), c.blue(), c.alpha()))
    }

    /// Straight-RGBA bytes for the `sw`×`sh` rect at (`sx`,`sy`)
    /// (getImageData semantics): out-of-bounds pixels are
    /// transparent black; a 0×0 rect is empty. `None` when
    /// the rect exceeds [`MAX_IMAGE_DATA_PIXELS`] (M206
    /// A200-M35) — the caller throws instead of allocating.
    pub fn image_data(&self, sx: i32, sy: i32, sw: u32, sh: u32) -> Option<Vec<u8>> {
        let pixels = (sw as u64).checked_mul(sh as u64)?;
        if pixels > MAX_IMAGE_DATA_PIXELS {
            return None;
        }
        let mut out = vec![0u8; (pixels as usize) * 4];
        let Some(target) = self.pixmap.as_ref() else {
            return Some(out);
        };
        for row in 0..sh {
            // i64: sx/sy near i32::MAX must not overflow.
            let y = sy as i64 + row as i64;
            if y < 0 || y >= self.height as i64 {
                continue;
            }
            for col in 0..sw {
                let x = sx as i64 + col as i64;
                if x < 0 || x >= self.width as i64 {
                    continue;
                }
                let Some(px) = target.pixel(x as u32, y as u32) else {
                    continue;
                };
                let c = px.demultiply();
                let i = (((row as u64) * (sw as u64) + col as u64) * 4) as usize;
                out[i] = c.red();
                out[i + 1] = c.green();
                out[i + 2] = c.blue();
                out[i + 3] = c.alpha();
            }
        }
        Some(out)
    }

    /// Full bitmap as straight RGBA (the composited image).
    fn straight_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity((self.width as usize) * (self.height as usize) * 4);
        if let Some(target) = self.pixmap.as_ref() {
            for px in target.pixels() {
                let c = px.demultiply();
                out.push(c.red());
                out.push(c.green());
                out.push(c.blue());
                out.push(c.alpha());
            }
        }
        out
    }

    /// The bitmap as a shareable decoded image (the display
    /// builder's `DisplayItem::Image` payload).
    pub fn to_decoded_image(&self) -> Rc<DecodedImage> {
        Rc::new(DecodedImage {
            width: self.width,
            height: self.height,
            rgba: self.straight_rgba(),
        })
    }

    /// The bitmap as PNG bytes (toDataURL), via the existing
    /// `encode_png`.
    pub fn to_png_bytes(&self) -> Vec<u8> {
        encode_png(&Pixmap {
            width: self.width,
            height: self.height,
            rgba: self.straight_rgba(),
        })
    }
}

#[cfg(all(test, feature = "skia"))]
mod tests {
    use super::*;

    fn red_surface() -> CanvasSurface {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(2.0, 2.0, 4.0, 4.0);
        s
    }

    #[test]
    fn fill_rect_pixels() {
        let s = red_surface();
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(0, 0), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.pixel(6, 6), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.pixel(10, 10), None);
    }

    #[test]
    fn clear_rect_erases() {
        let mut s = red_surface();
        s.clear_rect(2.0, 2.0, 4.0, 4.0);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn translate_moves_the_rect() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.translate(5.0, 0.0);
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(6, 1), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn scale_multiplies_the_rect() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.scale(2.0, 2.0);
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(4, 4), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn save_restore_restores_transform_and_colour() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.save();
        s.translate(5.0, 0.0);
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.restore();
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(6, 1), Some(PaintColor::new(0, 0, 0, 0)));
        // Restore on an empty stack is a no-op, not a panic.
        s.restore();
        assert_eq!(s.fill_color(), PaintColor::new(255, 0, 0, 255));
    }

    #[test]
    fn stroke_diagonal_marks_the_centre() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_stroke(PaintColor::new(0, 0, 255, 255));
        s.begin_path();
        s.move_to(0.0, 0.0);
        s.line_to(9.0, 9.0);
        s.stroke_path();
        assert_eq!(s.pixel(5, 5), Some(PaintColor::new(0, 0, 255, 255)));
        assert_eq!(s.pixel(0, 9), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn ensure_size_resets_and_blanks() {
        let mut s = red_surface();
        assert!(s.ensure_size(20, 5));
        assert_eq!(s.width(), 20);
        assert_eq!(s.height(), 5);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.fill_color(), PaintColor::BLACK);
        // No-change call keeps the pixels.
        let mut s2 = red_surface();
        assert!(s2.ensure_size(10, 10));
        assert_eq!(s2.pixel(3, 3), Some(PaintColor::new(255, 0, 0, 255)));
    }

    #[test]
    fn oversized_surface_is_refused() {
        assert!(CanvasSurface::new(100_000, 100_000).is_none());
        let mut s = CanvasSurface::new(10, 10).unwrap();
        assert!(!s.ensure_size(100_000, 100_000));
        assert_eq!(s.width(), 10);
    }

    #[test]
    fn zero_size_surface_is_transparent() {
        let s = CanvasSurface::new(0, 0).unwrap();
        assert_eq!(s.pixel(0, 0), None);
        assert_eq!(s.image_data(0, 0, 4, 4), Some(vec![0u8; 64]));
        assert_eq!(s.to_decoded_image().rgba.len(), 0);
    }

    #[test]
    fn image_data_clamps_to_the_bitmap() {
        let s = red_surface();
        // Rect straddling the right edge: in-bounds pixels red,
        // out-of-bounds transparent.
        let bytes = s.image_data(8, 8, 4, 4).unwrap();
        assert_eq!(bytes.len(), 64);
        // (8,8) is outside the red rect (2..6) -> transparent.
        assert_eq!(&bytes[0..4], &[0, 0, 0, 0]);
        let bytes = s.image_data(3, 3, 2, 2).unwrap();
        assert_eq!(&bytes[0..4], &[255, 0, 0, 255]);
        // Negative origin: the (-1,-1) corner is transparent,
        // (0,0) of the result maps to canvas (1,1) -> transparent.
        let bytes = s.image_data(-1, -1, 2, 2).unwrap();
        assert_eq!(&bytes[0..4], &[0, 0, 0, 0]);
        assert_eq!(&bytes[12..16], &[0, 0, 0, 0]);
    }

    /// M206 A200-M35: image_data over the pixel budget is
    /// refused (no allocation, no overflow panic), extreme
    /// origins do not overflow, path/save budgets cap and
    /// count instead of growing without bound.
    #[test]
    fn m206_canvas_budgets() {
        let s = red_surface();
        assert!(s.image_data(0, 0, u32::MAX, u32::MAX).is_none());
        assert!(s.image_data(0, 0, 100_000, 100_000).is_none());
        // At-cap rect is allowed (4096×4096 = 2^24).
        assert_eq!(
            s.image_data(0, 0, 4096, 4096).map(|b| b.len()),
            Some(4096 * 4096 * 4)
        );
        // Extreme origin: transparent, no i32 overflow.
        assert_eq!(
            s.image_data(i32::MAX, i32::MIN, 2, 2),
            Some(vec![0u8; 16])
        );

        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.move_to(0.0, 0.0);
        for i in 0..MAX_PATH_SEGMENTS + 100 {
            s.line_to(i as f32, 1.0);
        }
        s.close_path();
        assert_eq!(s.path_len(), MAX_PATH_SEGMENTS);
        assert_eq!(s.capped_path_segments(), 102); // 101 line_to + close
        // begin_path resets the budget.
        s.begin_path();
        s.line_to(1.0, 1.0);
        assert_eq!(s.path_len(), 1);

        let mut s = CanvasSurface::new(10, 10).unwrap();
        for _ in 0..MAX_SAVE_DEPTH + 50 {
            s.save();
        }
        assert_eq!(s.capped_saves(), 50);
        // Restores pop the real stack, then no-op (no panic).
        for _ in 0..MAX_SAVE_DEPTH + 50 {
            s.restore();
        }
        s.restore();
    }

    #[test]
    fn png_bytes_have_png_magic() {
        let s = red_surface();
        let png = s.to_png_bytes();
        assert_eq!(&png[0..8], &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    }
}
