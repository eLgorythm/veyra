//! Canvas 2d drawing surface (M85 Tier 1, M240 core completion).
//!
//! [`CanvasSurface`] owns one canvas element's offscreen bitmap
//! (a tiny-skia pixmap) plus the full 2d drawing state: CTM,
//! fill/stroke paint (solid / gradient / pattern), line style,
//! dash, global alpha + composite op, clip mask, font + text
//! alignment, the current path, and the save/restore stack.
//! It knows NOTHING about JS — the binding in `veyra-js`
//! (`canvas_bindings.rs`) resolves colours through the CSS
//! parser and forwards calls here. Every operation draws into
//! the SAME pixmap `image_data` / `to_png_bytes` /
//! `to_decoded_image` read back — no surface-only API.
//!
//! Pixels are stored premultiplied inside tiny-skia; every read
//! back to the outside world demultiplies.
//!
//! Size rules (HTML spec): the bitmap size is the
//! `width`/`height` attributes, default 300×150. `ensure_size`
//! is the ONE resize path — a resize blanks the bitmap and
//! clears the whole state (the HTML reset rule). A 0×0 surface
//! holds no pixmap; draws no-op, reads are transparent black.
//! A surface over [`MAX_PIXELS`] refuses to allocate (the
//! binding throws `RangeError`, never OOM).
//!
//! Documented deviations (M240):
//! - Radial gradients map onto tiny-skia's two-point conical
//!   shader (start radius folded into stop positions — exact
//!   for concentric circles, approximate otherwise). A
//!   degenerate linear gradient (start == end) or radial
//!   gradient (identical circles) paints nothing.
//! - Patterns snapshot the source bitmap at creation.
//! - `stroke_text` outlines by stamping the glyph mask at
//!   small offsets (fontdue exposes no glyph outlines).
//! - Text uses the same system-font candidates as the page
//!   rasterizer (DejaVu/Liberation); an unresolvable family
//!   falls back to DejaVu Sans, advances still measure.
//! - `is_point_in_stroke` tests the stroked outline path
//!   (dash ignored, per spec the dash does not affect it).

#[cfg(feature = "skia")]
use std::cell::RefCell;
#[cfg(feature = "skia")]
use std::rc::Rc;

#[cfg(feature = "skia")]
use tiny_skia::{
    BlendMode, Color as SkColor, FillRule, FilterQuality, GradientStop, LinearGradient, Mask,
    Paint, PathBuilder, Pattern, Pixmap as SkPixmap, PixmapPaint, Point as SkPoint,
    PremultipliedColorU8, RadialGradient, Rect as SkRect, Shader, SpreadMode, Stroke, StrokeDash,
    Transform as SkTransform,
};

#[cfg(feature = "skia")]
use veyra_resource::DecodedImage;

#[cfg(feature = "skia")]
use crate::display::PaintColor;
#[cfg(feature = "skia")]
use crate::raster::{encode_png, Pixmap};

/// Maximum bitmap area (pixels) a canvas allocates.
pub const MAX_PIXELS: u64 = 1 << 24;

/// M206 (A200-M35): maximum pixels one `image_data` read
/// allocates. Past the cap [`CanvasSurface::image_data`]
/// returns `None` and the JS binding throws `RangeError`.
pub const MAX_IMAGE_DATA_PIXELS: u64 = MAX_PIXELS;

/// M206 (A200-M35): maximum segments in the current path.
pub const MAX_PATH_SEGMENTS: usize = 262_144;

/// M206 (A200-M35): maximum `save()` stack depth.
pub const MAX_SAVE_DEPTH: usize = 1024;

/// Default bitmap size (HTML spec §4.12.4).
pub const DEFAULT_WIDTH: u32 = 300;
pub const DEFAULT_HEIGHT: u32 = 150;

// ---------------------------------------------------------------------------
// Paint + state types (M240)
// ---------------------------------------------------------------------------

/// One gradient's geometry + stops. Shared (`Rc<RefCell>`)
/// between the JS `CanvasGradient` object and any drawing
/// state referencing it, so `addColorStop` after assigning
/// `fillStyle` is visible at paint time (spec).
#[cfg(feature = "skia")]
#[derive(Debug, Clone)]
pub struct GradientSpec {
    pub x0: f32,
    pub y0: f32,
    pub r0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r1: f32,
    /// `(offset 0..=1, colour)` in insertion order.
    pub stops: Vec<(f32, PaintColor)>,
}

/// Pattern repetition (`createPattern` second argument).
#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternRepeat {
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

/// A pattern's snapshot bitmap (straight RGBA) + repetition.
#[cfg(feature = "skia")]
#[derive(Debug)]
pub struct PatternSpec {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub repeat: PatternRepeat,
}

/// What `fillStyle` / `strokeStyle` currently hold.
#[cfg(feature = "skia")]
#[derive(Debug, Clone)]
pub enum CanvasPaint {
    Solid(PaintColor),
    Linear(Rc<RefCell<GradientSpec>>),
    Radial(Rc<RefCell<GradientSpec>>),
    /// Conic: spec x0/y0 = centre, r0 = start angle (rad).
    Conic(Rc<RefCell<GradientSpec>>),
    Pattern(Rc<PatternSpec>),
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasLineCap {
    Butt,
    Round,
    Square,
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasLineJoin {
    Miter,
    Round,
    Bevel,
}

/// `globalCompositeOperation` values (all 26 spec modes;
/// tiny-skia implements every one).
#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositeOp {
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

#[cfg(feature = "skia")]
impl CompositeOp {
    /// Modes whose Porter-Duff coefficients erase the
    /// destination where the source is transparent. Tiny-skia
    /// path/pixmap blending only touches covered pixels, so
    /// these must render the source into a full-size layer and
    /// composite the layer over the whole bitmap (inside the
    /// clip) — otherwise `copy` / `destination-in` etc. would
    /// wrongly preserve the destination outside the shape.
    fn needs_source_layer(self) -> bool {
        matches!(
            self,
            CompositeOp::SourceIn
                | CompositeOp::SourceOut
                | CompositeOp::DestinationIn
                | CompositeOp::DestinationAtop
                | CompositeOp::Copy
        )
    }

    fn blend_mode(self) -> BlendMode {
        match self {
            CompositeOp::SourceOver => BlendMode::SourceOver,
            CompositeOp::SourceIn => BlendMode::SourceIn,
            CompositeOp::SourceOut => BlendMode::SourceOut,
            CompositeOp::SourceAtop => BlendMode::SourceAtop,
            CompositeOp::DestinationOver => BlendMode::DestinationOver,
            CompositeOp::DestinationIn => BlendMode::DestinationIn,
            CompositeOp::DestinationOut => BlendMode::DestinationOut,
            CompositeOp::DestinationAtop => BlendMode::DestinationAtop,
            CompositeOp::Lighter => BlendMode::Plus,
            CompositeOp::Copy => BlendMode::Source,
            CompositeOp::Xor => BlendMode::Xor,
            CompositeOp::Multiply => BlendMode::Multiply,
            CompositeOp::Screen => BlendMode::Screen,
            CompositeOp::Overlay => BlendMode::Overlay,
            CompositeOp::Darken => BlendMode::Darken,
            CompositeOp::Lighten => BlendMode::Lighten,
            CompositeOp::ColorDodge => BlendMode::ColorDodge,
            CompositeOp::ColorBurn => BlendMode::ColorBurn,
            CompositeOp::HardLight => BlendMode::HardLight,
            CompositeOp::SoftLight => BlendMode::SoftLight,
            CompositeOp::Difference => BlendMode::Difference,
            CompositeOp::Exclusion => BlendMode::Exclusion,
            CompositeOp::Hue => BlendMode::Hue,
            CompositeOp::Saturation => BlendMode::Saturation,
            CompositeOp::Color => BlendMode::Color,
            CompositeOp::Luminosity => BlendMode::Luminosity,
        }
    }
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    End,
    Left,
    Right,
    Center,
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBaseline {
    Alphabetic,
    Top,
    Hanging,
    Middle,
    Ideographic,
    Bottom,
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasFillRule {
    NonZero,
    EvenOdd,
}

/// One parsed `ctx.filter` function (M256).
#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilterOp {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Sepia(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    HueRotate(f32),
    DropShadow(f32, f32, f32, PaintColor),
}

/// Honest TextMetrics values (M256), px, baseline-relative.
#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy, Default)]
pub struct TextMetricsData {
    pub width: f32,
    pub actual_left: f32,
    pub actual_right: f32,
    pub actual_ascent: f32,
    pub actual_descent: f32,
    pub font_ascent: f32,
    pub font_descent: f32,
}

/// The parsed `font` state (binding parses the CSS font
/// shorthand; `raw` is the serialized value the getter
/// returns).
#[cfg(feature = "skia")]
#[derive(Debug, Clone)]
pub struct CanvasFont {
    pub size: f32,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub raw: String,
}

#[cfg(feature = "skia")]
impl Default for CanvasFont {
    fn default() -> Self {
        CanvasFont {
            size: 10.0,
            family: "sans-serif".to_string(),
            weight: 400,
            italic: false,
            raw: "10px sans-serif".to_string(),
        }
    }
}

#[cfg(feature = "skia")]
#[derive(Debug, Clone, Copy)]
pub enum PathSeg {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// The full drawing state `save`/`restore` push and pop
/// (everything except the current path and the bitmap).
#[cfg(feature = "skia")]
#[derive(Clone)]
struct DrawingState {
    transform: SkTransform,
    fill: CanvasPaint,
    stroke: CanvasPaint,
    line_width: f64,
    line_cap: CanvasLineCap,
    line_join: CanvasLineJoin,
    miter_limit: f64,
    dash: Vec<f64>,
    dash_offset: f64,
    global_alpha: f64,
    composite: CompositeOp,
    smoothing: bool,
    font: CanvasFont,
    text_align: TextAlign,
    text_baseline: TextBaseline,
    clip: Option<Mask>,
    shadow_color: PaintColor,
    shadow_blur: f64,
    shadow_ox: f64,
    shadow_oy: f64,
    filter: Vec<FilterOp>,
    filter_raw: String,
    direction: String,
    smoothing_quality: String,
    letter_spacing: f64,
    word_spacing: f64,
    font_kerning: String,
    font_stretch: String,
    font_variant_caps: String,
    text_rendering: String,
}

#[cfg(feature = "skia")]
impl Default for DrawingState {
    fn default() -> Self {
        DrawingState {
            transform: SkTransform::identity(),
            fill: CanvasPaint::Solid(PaintColor::BLACK),
            stroke: CanvasPaint::Solid(PaintColor::BLACK),
            line_width: 1.0,
            line_cap: CanvasLineCap::Butt,
            line_join: CanvasLineJoin::Miter,
            miter_limit: 10.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            global_alpha: 1.0,
            composite: CompositeOp::SourceOver,
            smoothing: true,
            font: CanvasFont::default(),
            text_align: TextAlign::Start,
            text_baseline: TextBaseline::Alphabetic,
            clip: None,
            shadow_color: PaintColor::new(0, 0, 0, 0),
            shadow_blur: 0.0,
            shadow_ox: 0.0,
            shadow_oy: 0.0,
            filter: Vec::new(),
            filter_raw: "none".to_string(),
            direction: "inherit".to_string(),
            smoothing_quality: "low".to_string(),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            font_kerning: "auto".to_string(),
            font_stretch: "normal".to_string(),
            font_variant_caps: "normal".to_string(),
            text_rendering: "auto".to_string(),
        }
    }
}

/// One canvas element's 2d surface.
#[cfg(feature = "skia")]
pub struct CanvasSurface {
    pixmap: Option<SkPixmap>,
    width: u32,
    height: u32,
    state: DrawingState,
    path: Vec<PathSeg>,
    saved: Vec<DrawingState>,
    capped_path_segments: usize,
    capped_saves: usize,
    /// True while rendering into a composite source layer
    /// (prevents nested layer allocation).
    in_composite_layer: bool,
    /// Single-entry font cache: (family, weight, italic, font).
    font_cache: Option<(String, u16, bool, Option<std::sync::Arc<fontdue::Font>>)>,
}

#[cfg(feature = "skia")]
impl std::fmt::Debug for CanvasSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasSurface")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("path_len", &self.path.len())
            .finish()
    }
}

#[cfg(feature = "skia")]
impl CanvasSurface {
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
            state: DrawingState::default(),
            path: Vec::new(),
            saved: Vec::new(),
            capped_path_segments: 0,
            capped_saves: 0,
            in_composite_layer: false,
            font_cache: None,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Resize to the live attribute size; a change blanks the
    /// bitmap AND resets the whole drawing state (HTML rule).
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
        self.reset_state();
        true
    }

    /// `reset()`: blank bitmap, default state, empty path,
    /// empty save stack (size unchanged).
    pub fn reset(&mut self) {
        if let Some(p) = self.pixmap.as_mut() {
            p.fill(SkColor::TRANSPARENT);
        }
        self.reset_state();
    }

    fn reset_state(&mut self) {
        self.state = DrawingState::default();
        self.path.clear();
        self.saved.clear();
    }

    /// Run one drawing operation, honouring full-canvas
    /// compositing for the modes in
    /// [`CompositeOp::needs_source_layer`]: render the source
    /// (source-over, globalAlpha applied) into a transparent
    /// full-size layer, then composite that layer over the
    /// destination inside the clip. `draw` returns whether
    /// anything was actually painted — a no-op draw (invalid
    /// geometry, empty gradient) must not erase the bitmap.
    fn shadow_visible(&self) -> bool {
        self.state.shadow_color.a > 0
            && (self.state.shadow_blur > 0.0
                || self.state.shadow_ox != 0.0
                || self.state.shadow_oy != 0.0)
    }

    fn with_source_layer(&mut self, draw: impl FnOnce(&mut Self) -> bool) {
        let op = self.state.composite;
        let effects = self.shadow_visible() || !self.state.filter.is_empty();
        if (!op.needs_source_layer() && !effects)
            || self.in_composite_layer
            || self.pixmap.is_none()
        {
            draw(self);
            return;
        }
        let Some(layer) = SkPixmap::new(self.width, self.height) else {
            draw(self);
            return;
        };
        let dest = self.pixmap.replace(layer).expect("pixmap checked above");
        self.in_composite_layer = true;
        self.state.composite = CompositeOp::SourceOver;
        let drew = draw(self);
        self.state.composite = op;
        self.in_composite_layer = false;
        let mut layer = self.pixmap.replace(dest).expect("layer installed above");
        if !drew {
            return;
        }
        if effects {
            // Shadow first (from the unfiltered silhouette),
            // then filter the layer, then composite it.
            let clip = self.state.clip.clone();
            if self.shadow_visible() {
                if let Some(shadow) = Self::shadow_pixmap(
                    &layer,
                    self.state.shadow_ox as f32,
                    self.state.shadow_oy as f32,
                    self.state.shadow_blur as f32,
                    self.state.shadow_color,
                ) {
                    if let Some(target) = self.pixmap.as_mut() {
                        let paint = PixmapPaint {
                            opacity: 1.0,
                            blend_mode: BlendMode::SourceOver,
                            quality: FilterQuality::Bilinear,
                        };
                        target.draw_pixmap(0, 0, shadow.as_ref(), &paint, SkTransform::identity(), clip.as_ref());
                    }
                }
            }
            let filter = self.state.filter.clone();
            Self::apply_filter(&mut layer, &filter, self.pixmap.as_mut(), clip.as_ref());
            if !op.needs_source_layer() {
                if let Some(target) = self.pixmap.as_mut() {
                    let paint = PixmapPaint {
                        opacity: 1.0,
                        blend_mode: op.blend_mode(),
                        quality: FilterQuality::Bilinear,
                    };
                    // Layer already carries the clip from the
                    // inner draw; do not clip twice.
                    target.draw_pixmap(0, 0, layer.as_ref(), &paint, SkTransform::identity(), None);
                }
                return;
            }
        }
        // Composite manually: tiny-skia's mask only scales
        // source alpha, so a masked-out pixel would still be
        // erased by `copy` — the clip must bound the whole
        // operation, preserving the destination outside it.
        let clip = self.state.clip.clone();
        if let Some(target) = self.pixmap.as_mut() {
            let clip_data: Option<&[u8]> = clip.as_ref().map(|m| m.data());
            for (i, (dest_px, src_px)) in target
                .pixels_mut()
                .iter_mut()
                .zip(layer.pixels().iter())
                .enumerate()
            {
                let coverage = clip_data.map(|d| d.get(i).copied().unwrap_or(0)).unwrap_or(255);
                if coverage == 0 {
                    continue;
                }
                let sa = src_px.alpha() as f32 / 255.0;
                let da = dest_px.alpha() as f32 / 255.0;
                let (fs, fd) = match op {
                    CompositeOp::SourceIn => (da, 0.0),
                    CompositeOp::SourceOut => (1.0 - da, 0.0),
                    CompositeOp::DestinationIn => (0.0, sa),
                    CompositeOp::DestinationAtop => (1.0 - da, sa),
                    CompositeOp::Copy => (1.0, 0.0),
                    _ => (1.0, 1.0 - sa),
                };
                let cov = coverage as f32 / 255.0;
                let chan = |sc: u8, dc: u8| -> u8 {
                    let comp = sc as f32 * fs + dc as f32 * fd;
                    let out = dc as f32 * (1.0 - cov) + comp * cov;
                    out.round().clamp(0.0, 255.0) as u8
                };
                let a = chan(src_px.alpha(), dest_px.alpha());
                let r = chan(src_px.red(), dest_px.red()).min(a);
                let g = chan(src_px.green(), dest_px.green()).min(a);
                let b = chan(src_px.blue(), dest_px.blue()).min(a);
                *dest_px = PremultipliedColorU8::from_rgba(r, g, b, a)
                    .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
            }
        }
    }

    /// Silhouette of `layer` tinted `color`, offset + blurred.
    fn shadow_pixmap(
        layer: &SkPixmap,
        ox: f32,
        oy: f32,
        blur: f32,
        color: PaintColor,
    ) -> Option<SkPixmap> {
        let (w, h) = (layer.width(), layer.height());
        let mut out = SkPixmap::new(w, h)?;
        let (dx, dy) = (ox.round() as i32, oy.round() as i32);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (sx, sy) = (x - dx, y - dy);
                if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                    continue;
                }
                let a = layer.pixel(sx as u32, sy as u32).map(|p| p.alpha()).unwrap_or(0);
                let alpha = (a as u32 * color.a as u32 / 255) as u8;
                let pm = |c: u8| (c as u32 * alpha as u32 / 255) as u8;
                {
                    let px = &mut out.pixels_mut()[(y * w as i32 + x) as usize];
                    *px = PremultipliedColorU8::from_rgba(pm(color.r), pm(color.g), pm(color.b), alpha)
                        .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
                }
            }
        }
        if blur > 0.0 {
            Self::box_blur(&mut out, (blur / 2.0).ceil() as i32);
        }
        Some(out)
    }

    /// Separable box blur (3 passes ~ gaussian), premultiplied.
    fn box_blur(pixmap: &mut SkPixmap, radius: i32) {
        if radius <= 0 {
            return;
        }
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        for _ in 0..3 {
            for horizontal in [true, false] {
                let src: Vec<[u8; 4]> = pixmap
                    .pixels()
                    .iter()
                    .map(|p| [p.red(), p.green(), p.blue(), p.alpha()])
                    .collect();
                let get = |x: i32, y: i32| -> [u8; 4] {
                    let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
                    src[(y * w + x) as usize]
                };
                for y in 0..h {
                    for x in 0..w {
                        let mut acc = [0u32; 4];
                        let mut n = 0u32;
                        for d in -radius..=radius {
                            let px = if horizontal { get(x + d, y) } else { get(x, y + d) };
                            for c in 0..4 {
                                acc[c] += px[c] as u32;
                            }
                            n += 1;
                        }
                        let v = |c: usize| (acc[c] / n) as u8;
                        {
                            let px = &mut pixmap.pixels_mut()[(y * w + x) as usize];
                            *px = PremultipliedColorU8::from_rgba(
                                v(0).min(v(3)),
                                v(1).min(v(3)),
                                v(2).min(v(3)),
                                v(3),
                            )
                            .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
                        }
                    }
                }
            }
        }
    }

    /// Apply parsed filter ops to a rendered layer in place;
    /// drop-shadow paints under the layer onto `dest`.
    fn apply_filter(
        layer: &mut SkPixmap,
        ops: &[FilterOp],
        mut dest: Option<&mut SkPixmap>,
        clip: Option<&Mask>,
    ) {
        for op in ops {
            match *op {
                FilterOp::Blur(px) => Self::box_blur(layer, (px / 2.0).ceil() as i32),
                FilterOp::DropShadow(ox, oy, blur, color) => {
                    if let (Some(shadow), Some(target)) =
                        (Self::shadow_pixmap(layer, ox, oy, blur, color), dest.as_deref_mut())
                    {
                        let paint = PixmapPaint {
                            opacity: 1.0,
                            blend_mode: BlendMode::SourceOver,
                            quality: FilterQuality::Bilinear,
                        };
                        target.draw_pixmap(0, 0, shadow.as_ref(), &paint, SkTransform::identity(), clip);
                    }
                }
                _ => {
                    for px in layer.pixels_mut().iter_mut() {
                        let c = px.demultiply();
                        let (mut r, mut g, mut b, mut a) = (
                            c.red() as f32 / 255.0,
                            c.green() as f32 / 255.0,
                            c.blue() as f32 / 255.0,
                            c.alpha() as f32 / 255.0,
                        );
                        match *op {
                            FilterOp::Brightness(k) => {
                                r *= k; g *= k; b *= k;
                            }
                            FilterOp::Contrast(k) => {
                                let f = |v: f32| (v - 0.5) * k + 0.5;
                                r = f(r); g = f(g); b = f(b);
                            }
                            FilterOp::Grayscale(k) => {
                                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                                r += (lum - r) * k; g += (lum - g) * k; b += (lum - b) * k;
                            }
                            FilterOp::Sepia(k) => {
                                let (sr, sg, sb) = (
                                    0.393 * r + 0.769 * g + 0.189 * b,
                                    0.349 * r + 0.686 * g + 0.168 * b,
                                    0.272 * r + 0.534 * g + 0.131 * b,
                                );
                                r += (sr - r) * k; g += (sg - g) * k; b += (sb - b) * k;
                            }
                            FilterOp::Invert(k) => {
                                r += (1.0 - 2.0 * r) * k;
                                g += (1.0 - 2.0 * g) * k;
                                b += (1.0 - 2.0 * b) * k;
                            }
                            FilterOp::Opacity(k) => a *= k,
                            FilterOp::Saturate(k) => {
                                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                                r = lum + (r - lum) * k;
                                g = lum + (g - lum) * k;
                                b = lum + (b - lum) * k;
                            }
                            FilterOp::HueRotate(deg) => {
                                let rad = deg.to_radians();
                                let (cos, sin) = (rad.cos(), rad.sin());
                                let (nr, ng, nb) = (
                                    (0.213 + cos * 0.787 - sin * 0.213) * r
                                        + (0.715 - cos * 0.715 - sin * 0.715) * g
                                        + (0.072 - cos * 0.072 + sin * 0.928) * b,
                                    (0.213 - cos * 0.213 + sin * 0.143) * r
                                        + (0.715 + cos * 0.285 + sin * 0.140) * g
                                        + (0.072 - cos * 0.072 - sin * 0.283) * b,
                                    (0.213 - cos * 0.213 - sin * 0.787) * r
                                        + (0.715 - cos * 0.715 + sin * 0.715) * g
                                        + (0.072 + cos * 0.928 + sin * 0.072) * b,
                                );
                                r = nr; g = ng; b = nb;
                            }
                            _ => {}
                        }
                        let a8 = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                        let pm = |v: f32| {
                            (v.clamp(0.0, 1.0) * a.clamp(0.0, 1.0) * 255.0).round() as u8
                        };
                        *px = PremultipliedColorU8::from_rgba(pm(r), pm(g), pm(b), a8)
                            .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
                    }
                }
            }
        }
    }

    // --- state accessors (binding getters/setters) ---

    pub fn set_fill_paint(&mut self, paint: CanvasPaint) {
        self.state.fill = paint;
    }
    pub fn set_stroke_paint(&mut self, paint: CanvasPaint) {
        self.state.stroke = paint;
    }
    pub fn fill_paint(&self) -> &CanvasPaint {
        &self.state.fill
    }
    pub fn stroke_paint(&self) -> &CanvasPaint {
        &self.state.stroke
    }
    /// Legacy solid-colour accessors (M85 shape).
    pub fn set_fill(&mut self, c: PaintColor) {
        self.state.fill = CanvasPaint::Solid(c);
    }
    pub fn set_stroke(&mut self, c: PaintColor) {
        self.state.stroke = CanvasPaint::Solid(c);
    }
    pub fn fill_color(&self) -> PaintColor {
        match &self.state.fill {
            CanvasPaint::Solid(c) => *c,
            _ => PaintColor::BLACK,
        }
    }
    pub fn stroke_color(&self) -> PaintColor {
        match &self.state.stroke {
            CanvasPaint::Solid(c) => *c,
            _ => PaintColor::BLACK,
        }
    }

    pub fn line_width(&self) -> f64 {
        self.state.line_width
    }
    pub fn set_line_width(&mut self, v: f64) {
        if v.is_finite() && v > 0.0 {
            self.state.line_width = v;
        }
    }
    pub fn line_cap(&self) -> CanvasLineCap {
        self.state.line_cap
    }
    pub fn set_line_cap(&mut self, v: CanvasLineCap) {
        self.state.line_cap = v;
    }
    pub fn line_join(&self) -> CanvasLineJoin {
        self.state.line_join
    }
    pub fn set_line_join(&mut self, v: CanvasLineJoin) {
        self.state.line_join = v;
    }
    pub fn miter_limit(&self) -> f64 {
        self.state.miter_limit
    }
    pub fn set_miter_limit(&mut self, v: f64) {
        if v.is_finite() && v > 0.0 {
            self.state.miter_limit = v;
        }
    }
    pub fn dash(&self) -> &[f64] {
        &self.state.dash
    }
    /// Caller (binding) validated: finite, non-negative;
    /// odd lists already duplicated.
    pub fn set_dash(&mut self, dash: Vec<f64>) {
        self.state.dash = dash;
    }
    pub fn dash_offset(&self) -> f64 {
        self.state.dash_offset
    }
    pub fn set_dash_offset(&mut self, v: f64) {
        if v.is_finite() {
            self.state.dash_offset = v;
        }
    }
    pub fn global_alpha(&self) -> f64 {
        self.state.global_alpha
    }
    pub fn set_global_alpha(&mut self, v: f64) {
        if v.is_finite() && (0.0..=1.0).contains(&v) {
            self.state.global_alpha = v;
        }
    }
    pub fn composite(&self) -> CompositeOp {
        self.state.composite
    }
    pub fn set_composite(&mut self, op: CompositeOp) {
        self.state.composite = op;
    }
    pub fn smoothing(&self) -> bool {
        self.state.smoothing
    }
    pub fn set_smoothing(&mut self, v: bool) {
        self.state.smoothing = v;
    }
    pub fn font(&self) -> &CanvasFont {
        &self.state.font
    }
    pub fn set_font(&mut self, font: CanvasFont) {
        self.state.font = font;
    }
    pub fn text_align(&self) -> TextAlign {
        self.state.text_align
    }
    pub fn set_text_align(&mut self, v: TextAlign) {
        self.state.text_align = v;
    }
    pub fn text_baseline(&self) -> TextBaseline {
        self.state.text_baseline
    }
    pub fn set_text_baseline(&mut self, v: TextBaseline) {
        self.state.text_baseline = v;
    }
    // M256 tier-2 state accessors.
    pub fn shadow_color(&self) -> PaintColor { self.state.shadow_color }
    pub fn set_shadow_color(&mut self, c: PaintColor) { self.state.shadow_color = c; }
    pub fn shadow_blur(&self) -> f64 { self.state.shadow_blur }
    pub fn set_shadow_blur(&mut self, v: f64) {
        if v.is_finite() && v >= 0.0 { self.state.shadow_blur = v; }
    }
    pub fn shadow_ox(&self) -> f64 { self.state.shadow_ox }
    pub fn set_shadow_ox(&mut self, v: f64) {
        if v.is_finite() { self.state.shadow_ox = v; }
    }
    pub fn shadow_oy(&self) -> f64 { self.state.shadow_oy }
    pub fn set_shadow_oy(&mut self, v: f64) {
        if v.is_finite() { self.state.shadow_oy = v; }
    }
    pub fn filter_raw(&self) -> &str { &self.state.filter_raw }
    pub fn set_filter(&mut self, ops: Vec<FilterOp>, raw: String) {
        self.state.filter = ops;
        self.state.filter_raw = raw;
    }
    pub fn direction(&self) -> &str { &self.state.direction }
    pub fn set_direction(&mut self, v: &str) {
        if matches!(v, "ltr" | "rtl" | "inherit") { self.state.direction = v.to_string(); }
    }
    pub fn smoothing_quality(&self) -> &str { &self.state.smoothing_quality }
    pub fn set_smoothing_quality(&mut self, v: &str) {
        if matches!(v, "low" | "medium" | "high") {
            self.state.smoothing_quality = v.to_string();
        }
    }
    pub fn letter_spacing(&self) -> f64 { self.state.letter_spacing }
    pub fn set_letter_spacing(&mut self, v: f64) {
        if v.is_finite() { self.state.letter_spacing = v; }
    }
    pub fn word_spacing(&self) -> f64 { self.state.word_spacing }
    pub fn set_word_spacing(&mut self, v: f64) {
        if v.is_finite() { self.state.word_spacing = v; }
    }
    pub fn font_kerning(&self) -> &str { &self.state.font_kerning }
    pub fn set_font_kerning(&mut self, v: &str) {
        if matches!(v, "auto" | "normal" | "none") { self.state.font_kerning = v.to_string(); }
    }
    pub fn font_stretch(&self) -> &str { &self.state.font_stretch }
    pub fn set_font_stretch(&mut self, v: &str) {
        if matches!(v, "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
            | "normal" | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded") {
            self.state.font_stretch = v.to_string();
        }
    }
    pub fn font_variant_caps(&self) -> &str { &self.state.font_variant_caps }
    pub fn set_font_variant_caps(&mut self, v: &str) {
        if matches!(v, "normal" | "small-caps" | "all-small-caps" | "petite-caps"
            | "all-petite-caps" | "unicase" | "titling-caps") {
            self.state.font_variant_caps = v.to_string();
        }
    }
    pub fn text_rendering(&self) -> &str { &self.state.text_rendering }
    pub fn set_text_rendering(&mut self, v: &str) {
        if matches!(v, "auto" | "optimizeSpeed" | "optimizeLegibility" | "geometricPrecision") {
            self.state.text_rendering = v.to_string();
        }
    }

    pub fn save(&mut self) {
        if self.saved.len() >= MAX_SAVE_DEPTH {
            self.capped_saves += 1;
            return;
        }
        self.saved.push(self.state.clone());
    }

    pub fn restore(&mut self) {
        if let Some(s) = self.saved.pop() {
            self.state = s;
        }
    }

    pub fn capped_path_segments(&self) -> usize {
        self.capped_path_segments
    }
    pub fn capped_saves(&self) -> usize {
        self.capped_saves
    }
    pub fn path_len(&self) -> usize {
        self.path.len()
    }

    // --- transforms ---

    pub fn scale(&mut self, sx: f32, sy: f32) {
        if sx.is_finite() && sy.is_finite() {
            self.state.transform = self
                .state
                .transform
                .pre_concat(SkTransform::from_scale(sx, sy));
        }
    }
    pub fn translate(&mut self, tx: f32, ty: f32) {
        if tx.is_finite() && ty.is_finite() {
            self.state.transform = self
                .state
                .transform
                .pre_concat(SkTransform::from_translate(tx, ty));
        }
    }
    pub fn rotate(&mut self, angle_rad: f32) {
        if angle_rad.is_finite() {
            self.state.transform = self
                .state
                .transform
                .pre_concat(SkTransform::from_rotate(angle_rad.to_degrees()));
        }
    }
    /// `transform(a,b,c,d,e,f)`: post-multiply the CTM.
    pub fn transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        if [a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
            self.state.transform = self
                .state
                .transform
                .pre_concat(SkTransform::from_row(a, b, c, d, e, f));
        }
    }
    pub fn set_transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        if [a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
            self.state.transform = SkTransform::from_row(a, b, c, d, e, f);
        }
    }
    pub fn reset_transform(&mut self) {
        self.state.transform = SkTransform::identity();
    }
    /// CTM as canvas `(a, b, c, d, e, f)`.
    pub fn transform_components(&self) -> (f32, f32, f32, f32, f32, f32) {
        let t = self.state.transform;
        (t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
    }

    // --- paint construction ---

    fn sk_color(c: PaintColor, alpha_scale: f32) -> SkColor {
        let a = (c.a as f32 * alpha_scale).round().clamp(0.0, 255.0) as u8;
        SkColor::from_rgba8(c.r, c.g, c.b, a)
    }

    /// Build the tiny-skia paint for a `CanvasPaint` under the
    /// current alpha/composite. `None` = paints nothing
    /// (empty gradient stops, degenerate gradient, empty
    /// pattern). The pattern pixmap is returned alongside so
    /// the shader's borrow outlives the draw.
    /// Pattern paint is NOT built here: patterns tile through
    /// `fill_geometry` / `stroke_built_path` so repeat-x/y and
    /// no-repeat are exact (tiny-skia's pattern shader has a
    /// single spread mode for both axes and Pad smears edges).
    fn make_paint(&self, spec: &CanvasPaint) -> Option<Paint<'static>> {
        let alpha = self.state.global_alpha as f32;
        let blend = self.state.composite.blend_mode();
        let shader: Shader = match spec {
            CanvasPaint::Solid(c) => Shader::SolidColor(Self::sk_color(*c, alpha)),
            CanvasPaint::Linear(g) => {
                let g = g.borrow();
                if g.stops.is_empty() || (g.x0 == g.x1 && g.y0 == g.y1) {
                    return None;
                }
                let stops = Self::gradient_stops(&g.stops, alpha);
                LinearGradient::new(
                    SkPoint::from_xy(g.x0, g.y0),
                    SkPoint::from_xy(g.x1, g.y1),
                    stops,
                    SpreadMode::Pad,
                    SkTransform::identity(),
                )?
            }
            CanvasPaint::Radial(g) => {
                let g = g.borrow();
                if g.stops.is_empty() {
                    return None;
                }
                if g.x0 == g.x1 && g.y0 == g.y1 && g.r0 == g.r1 {
                    return None;
                }
                if g.r1 <= 0.0 {
                    // End circle is a point: everything past it
                    // takes the last stop colour.
                    let last = g.stops.last().unwrap().1;
                    Shader::SolidColor(Self::sk_color(last, alpha))
                } else {
                    // Fold r0 into stop positions (exact when
                    // concentric): shader t = radius / r1.
                    let mut stops: Vec<(f32, PaintColor)> = Vec::with_capacity(g.stops.len() + 2);
                    let first = g.stops.first().unwrap().1;
                    stops.push((0.0, first));
                    for (offset, color) in &g.stops {
                        let radius = g.r0 + offset * (g.r1 - g.r0);
                        stops.push(((radius / g.r1).clamp(0.0, 1.0), *color));
                    }
                    stops.push((1.0, g.stops.last().unwrap().1));
                    let stops = Self::gradient_stops(&stops, alpha);
                    RadialGradient::new(
                        SkPoint::from_xy(g.x0, g.y0),
                        SkPoint::from_xy(g.x1, g.y1),
                        g.r1,
                        stops,
                        SpreadMode::Pad,
                        SkTransform::identity(),
                    )?
                }
            }
            CanvasPaint::Pattern(_) | CanvasPaint::Conic(_) => return None,
        };
        Some(Paint {
            shader,
            blend_mode: blend,
            anti_alias: true,
            force_hq_pipeline: false,
        })
    }

    fn gradient_stops(stops: &[(f32, PaintColor)], alpha: f32) -> Vec<GradientStop> {
        let mut sorted: Vec<(f32, PaintColor)> = stops.to_vec();
        sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        sorted
            .into_iter()
            .map(|(offset, color)| GradientStop::new(offset, Self::sk_color(color, alpha)))
            .collect()
    }

    /// Straight RGBA bytes → premultiplied pixmap.
    fn pixmap_from_straight(width: u32, height: u32, rgba: &[u8]) -> Option<SkPixmap> {
        let mut pixmap = SkPixmap::new(width, height)?;
        let pixels = pixmap.pixels_mut();
        for (i, px) in pixels.iter_mut().enumerate() {
            let base = i * 4;
            if base + 3 >= rgba.len() {
                break;
            }
            let (r, g, b, a) = (rgba[base], rgba[base + 1], rgba[base + 2], rgba[base + 3]);
            let pm = |c: u8| (c as u16 * a as u16 / 255) as u8;
            *px = PremultipliedColorU8::from_rgba(pm(r), pm(g), pm(b), a)
                .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
        }
        Some(pixmap)
    }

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
        self.with_source_layer(|s| s.fill_rect_inner(rect));
    }

    fn fill_rect_inner(&mut self, rect: SkRect) -> bool {
        if matches!(self.state.fill, CanvasPaint::Pattern(_) | CanvasPaint::Conic(_)) {
            let mut b = PathBuilder::new();
            b.push_rect(rect);
            return match b.finish() {
                Some(path) => self.fill_geometry(&path, CanvasFillRule::NonZero),
                None => false,
            };
        }
        let Some(paint) = self.make_paint(&self.state.fill.clone()) else {
            return false;
        };
        let transform = self.state.transform;
        let clip = self.state.clip.clone();
        match self.pixmap.as_mut() {
            Some(target) => {
                target.fill_rect(rect, &paint, transform, clip.as_ref());
                true
            }
            None => false,
        }
    }

    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return;
        }
        let mut b = PathBuilder::new();
        if let Some(rect) = SkRect::from_xywh(x, y, w, h) {
            b.push_rect(rect);
        } else if let Some(rect) = Self::norm_rect(x, y, w, h) {
            b.push_rect(rect);
        } else {
            return;
        }
        let Some(path) = b.finish() else { return };
        self.with_source_layer(|s| s.stroke_built_path(&path));
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let Some(rect) = Self::norm_rect(x, y, w, h) else {
            return;
        };
        let paint = Paint {
            shader: Shader::SolidColor(SkColor::TRANSPARENT),
            blend_mode: BlendMode::Clear,
            anti_alias: true,
            force_hq_pipeline: false,
        };
        let transform = self.state.transform;
        let clip = self.state.clip.clone();
        if let Some(target) = self.pixmap.as_mut() {
            target.fill_rect(rect, &paint, transform, clip.as_ref());
        }
    }

    // --- paths ---

    pub fn begin_path(&mut self) {
        self.path.clear();
    }

    fn push_seg(&mut self, seg: PathSeg) {
        if self.path.len() >= MAX_PATH_SEGMENTS {
            self.capped_path_segments += 1;
            return;
        }
        self.path.push(seg);
    }

    fn current_point(&self) -> Option<(f32, f32)> {
        for seg in self.path.iter().rev() {
            match *seg {
                PathSeg::MoveTo(x, y) | PathSeg::LineTo(x, y) => return Some((x, y)),
                PathSeg::QuadTo(_, _, x, y) => return Some((x, y)),
                PathSeg::CubicTo(_, _, _, _, x, y) => return Some((x, y)),
                PathSeg::Close => {
                    // Current point becomes the subpath start.
                    return self.subpath_start();
                }
            }
        }
        None
    }

    fn subpath_start(&self) -> Option<(f32, f32)> {
        let mut start = None;
        for seg in &self.path {
            if let PathSeg::MoveTo(x, y) = *seg {
                start = Some((x, y));
            }
        }
        start
    }

    fn has_current_subpath(&self) -> bool {
        matches!(self.path.last(), Some(seg) if !matches!(seg, PathSeg::Close))
            && self.path.iter().any(|s| matches!(s, PathSeg::MoveTo(..)))
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.push_seg(PathSeg::MoveTo(x, y));
        }
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if !self.has_current_subpath() {
            self.push_seg(PathSeg::MoveTo(x, y));
        } else {
            self.push_seg(PathSeg::LineTo(x, y));
        }
    }

    pub fn close_path(&mut self) {
        if self.has_current_subpath() {
            self.push_seg(PathSeg::Close);
        }
    }

    pub fn quadratic_curve_to(&mut self, cpx: f32, cpy: f32, x: f32, y: f32) {
        if ![cpx, cpy, x, y].iter().all(|v| v.is_finite()) {
            return;
        }
        if !self.has_current_subpath() {
            self.push_seg(PathSeg::MoveTo(cpx, cpy));
        }
        self.push_seg(PathSeg::QuadTo(cpx, cpy, x, y));
    }

    pub fn bezier_curve_to(&mut self, cp1x: f32, cp1y: f32, cp2x: f32, cp2y: f32, x: f32, y: f32) {
        if ![cp1x, cp1y, cp2x, cp2y, x, y].iter().all(|v| v.is_finite()) {
            return;
        }
        if !self.has_current_subpath() {
            self.push_seg(PathSeg::MoveTo(cp1x, cp1y));
        }
        self.push_seg(PathSeg::CubicTo(cp1x, cp1y, cp2x, cp2y, x, y));
    }

    /// Flatten an elliptical arc into line segments appended
    /// to the path. Angles in radians, already normalised by
    /// the caller into a signed sweep.
    fn append_arc(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rotation: f32,
        start: f32,
        sweep: f32,
    ) {
        let point = |angle: f32| {
            let (sin_r, cos_r) = rotation.sin_cos();
            let ex = rx * angle.cos();
            let ey = ry * angle.sin();
            (cx + ex * cos_r - ey * sin_r, cy + ex * sin_r + ey * cos_r)
        };
        let (sx, sy) = point(start);
        if !self.has_current_subpath() {
            self.push_seg(PathSeg::MoveTo(sx, sy));
        } else if let Some((cxp, cyp)) = self.current_point() {
            if (cxp - sx).abs() > 0.001 || (cyp - sy).abs() > 0.001 {
                self.push_seg(PathSeg::LineTo(sx, sy));
            }
        }
        if sweep == 0.0 {
            return;
        }
        let segments = ((sweep.abs() / (std::f32::consts::PI / 24.0)).ceil() as usize)
            .clamp(2, 1024);
        for i in 1..=segments {
            let angle = start + sweep * (i as f32 / segments as f32);
            let (x, y) = point(angle);
            self.push_seg(PathSeg::LineTo(x, y));
        }
    }

    /// Normalise an arc sweep per the HTML arc algorithm:
    /// returns the signed sweep from `start` to `end`.
    fn arc_sweep(start: f32, end: f32, counterclockwise: bool) -> f32 {
        let tau = std::f32::consts::TAU;
        let mut sweep = (end - start) % tau;
        if !counterclockwise {
            if sweep < 0.0 {
                sweep += tau;
            }
            if sweep == 0.0 && end != start {
                sweep = tau;
            }
        } else {
            if sweep > 0.0 {
                sweep -= tau;
            }
            if sweep == 0.0 && end != start {
                sweep = -tau;
            }
        }
        // A full turn or more in the spec algorithm means the
        // whole ellipse when |end-start| >= 2π.
        if (end - start).abs() >= tau {
            sweep = if counterclockwise { -tau } else { tau };
        }
        sweep
    }

    /// `arc` — radius validated non-negative by the binding
    /// (negative throws IndexSizeError there).
    pub fn arc(&mut self, x: f32, y: f32, radius: f32, start: f32, end: f32, ccw: bool) {
        if ![x, y, radius, start, end].iter().all(|v| v.is_finite()) || radius < 0.0 {
            return;
        }
        let sweep = Self::arc_sweep(start, end, ccw);
        self.append_arc(x, y, radius, radius, 0.0, start, sweep);
    }

    pub fn ellipse(
        &mut self,
        x: f32,
        y: f32,
        rx: f32,
        ry: f32,
        rotation: f32,
        start: f32,
        end: f32,
        ccw: bool,
    ) {
        if ![x, y, rx, ry, rotation, start, end]
            .iter()
            .all(|v| v.is_finite())
            || rx < 0.0
            || ry < 0.0
        {
            return;
        }
        let sweep = Self::arc_sweep(start, end, ccw);
        self.append_arc(x, y, rx, ry, rotation, start, sweep);
    }

    pub fn arc_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, radius: f32) {
        if ![x1, y1, x2, y2, radius].iter().all(|v| v.is_finite()) || radius < 0.0 {
            return;
        }
        let Some((x0, y0)) = self.current_point().filter(|_| self.has_current_subpath()) else {
            // No subpath: behaves as moveTo(x1, y1) (spec).
            self.push_seg(PathSeg::MoveTo(x1, y1));
            return;
        };
        if radius == 0.0 || (x0 == x1 && y0 == y1) || (x1 == x2 && y1 == y2) {
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        // Tangent-arc geometry: vectors from the corner.
        let v1 = (x0 - x1, y0 - y1);
        let v2 = (x2 - x1, y2 - y1);
        let len1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
        let len2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
        if len1 == 0.0 || len2 == 0.0 {
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        let u1 = (v1.0 / len1, v1.1 / len1);
        let u2 = (v2.0 / len2, v2.1 / len2);
        let dot = (u1.0 * u2.0 + u1.1 * u2.1).clamp(-1.0, 1.0);
        if dot < -0.9999 {
            // Collinear, opposite directions: line to corner.
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        if dot > 0.9999 {
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        let half_angle = (dot.acos()) / 2.0;
        let tan_half = half_angle.tan();
        if tan_half == 0.0 || !tan_half.is_finite() {
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        let dist = radius / tan_half;
        let t1 = (x1 + u1.0 * dist, y1 + u1.1 * dist);
        let t2 = (x1 + u2.0 * dist, y1 + u2.1 * dist);
        // Centre: along the angle bisector at radius/sin(half).
        let bisector = (u1.0 + u2.0, u1.1 + u2.1);
        let blen = (bisector.0 * bisector.0 + bisector.1 * bisector.1).sqrt();
        if blen == 0.0 {
            self.push_seg(PathSeg::LineTo(x1, y1));
            return;
        }
        let centre_dist = radius / half_angle.sin();
        let centre = (
            x1 + bisector.0 / blen * centre_dist,
            y1 + bisector.1 / blen * centre_dist,
        );
        let start_angle = (t1.1 - centre.1).atan2(t1.0 - centre.0);
        let end_angle = (t2.1 - centre.1).atan2(t2.0 - centre.0);
        // Direction: sign of the cross product u1 × u2 decides
        // which way around the centre the short arc runs.
        let cross = u1.0 * u2.1 - u1.1 * u2.0;
        let sweep = Self::arc_sweep(start_angle, end_angle, cross > 0.0);
        // Line to the first tangent point, then the arc.
        if (x0 - t1.0).abs() > 0.001 || (y0 - t1.1).abs() > 0.001 {
            self.push_seg(PathSeg::LineTo(t1.0, t1.1));
        }
        self.append_arc(centre.0, centre.1, radius, radius, 0.0, start_angle, sweep);
    }

    pub fn rect_path(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return;
        }
        self.push_seg(PathSeg::MoveTo(x, y));
        self.push_seg(PathSeg::LineTo(x + w, y));
        self.push_seg(PathSeg::LineTo(x + w, y + h));
        self.push_seg(PathSeg::LineTo(x, y + h));
        self.push_seg(PathSeg::Close);
    }

    /// `roundRect` with per-corner (rx, ry) radii in
    /// TL, TR, BR, BL order, already validated/clamped by the
    /// binding (negative throws RangeError there).
    pub fn round_rect_path(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radii: [(f32, f32); 4],
    ) {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return;
        }
        // Normalise negative sizes by flipping the origin and
        // mirroring corner order.
        let (mut x, mut w) = (x, w);
        let (mut y, mut h) = (y, h);
        let mut r = radii;
        if w < 0.0 {
            x += w;
            w = -w;
            r = [r[1], r[0], r[3], r[2]];
        }
        if h < 0.0 {
            y += h;
            h = -h;
            r = [r[3], r[2], r[1], r[0]];
        }
        // Scale radii down when adjacent corners overflow.
        let mut scale = 1.0f32;
        let pairs = [
            (r[0].0 + r[1].0, w),
            (r[3].0 + r[2].0, w),
            (r[0].1 + r[3].1, h),
            (r[1].1 + r[2].1, h),
        ];
        for (sum, side) in pairs {
            if sum > side && sum > 0.0 {
                scale = scale.min(side / sum);
            }
        }
        for corner in r.iter_mut() {
            corner.0 *= scale;
            corner.1 *= scale;
        }
        let [tl, tr, br, bl] = r;
        let pi = std::f32::consts::PI;
        self.push_seg(PathSeg::MoveTo(x + tl.0, y));
        self.push_seg(PathSeg::LineTo(x + w - tr.0, y));
        self.append_arc(x + w - tr.0, y + tr.1, tr.0, tr.1, 0.0, -pi / 2.0, pi / 2.0);
        self.push_seg(PathSeg::LineTo(x + w, y + h - br.1));
        self.append_arc(x + w - br.0, y + h - br.1, br.0, br.1, 0.0, 0.0, pi / 2.0);
        self.push_seg(PathSeg::LineTo(x + bl.0, y + h));
        self.append_arc(x + bl.0, y + h - bl.1, bl.0, bl.1, 0.0, pi / 2.0, pi / 2.0);
        self.push_seg(PathSeg::LineTo(x, y + tl.1));
        self.append_arc(x + tl.0, y + tl.1, tl.0, tl.1, 0.0, pi, pi / 2.0);
        self.push_seg(PathSeg::Close);
    }

    fn build_path(&self) -> Option<tiny_skia::Path> {
        self.build_path_from(&self.path)
    }

    fn build_path_from(&self, segs: &[PathSeg]) -> Option<tiny_skia::Path> {
        if segs.is_empty() {
            return None;
        }
        let mut b = PathBuilder::new();
        for seg in segs {
            match *seg {
                PathSeg::MoveTo(x, y) => b.move_to(x, y),
                PathSeg::LineTo(x, y) => b.line_to(x, y),
                PathSeg::QuadTo(cx, cy, x, y) => b.quad_to(cx, cy, x, y),
                PathSeg::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    b.cubic_to(c1x, c1y, c2x, c2y, x, y)
                }
                PathSeg::Close => b.close(),
            }
        }
        b.finish()
    }

    fn sk_fill_rule(rule: CanvasFillRule) -> FillRule {
        match rule {
            CanvasFillRule::NonZero => FillRule::Winding,
            CanvasFillRule::EvenOdd => FillRule::EvenOdd,
        }
    }

    /// Fill a built geometry path with the current fill paint
    /// (pattern tiles exactly; other paints go through the
    /// shader), honouring CTM, clip, alpha, composite.
    /// Rasterise a conic gradient through a geometry mask:
    /// per-pixel angle around the centre (user space, CTM
    /// inverse-mapped), stop interpolation in straight RGBA.
    fn fill_conic(&mut self, spec: &GradientSpec, mask: &Mask) -> bool {
        if spec.stops.is_empty() || self.width == 0 || self.height == 0 {
            return false;
        }
        let mut stops = spec.stops.clone();
        stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let alpha = self.state.global_alpha as f32;
        let inv = self.state.transform.invert();
        let (w, h) = (self.width, self.height);
        let Some(mut layer) = SkPixmap::new(w, h) else { return false };
        for y in 0..h {
            for x in 0..w {
                let cov = mask.data().get((y * w + x) as usize).copied().unwrap_or(0);
                if cov == 0 {
                    continue;
                }
                let (ux, uy) = match inv {
                    Some(t) => {
                        let mut pt = SkPoint::from_xy(x as f32 + 0.5, y as f32 + 0.5);
                        t.map_point(&mut pt);
                        (pt.x, pt.y)
                    }
                    None => (x as f32 + 0.5, y as f32 + 0.5),
                };
                let mut t = ((uy - spec.y0).atan2(ux - spec.x0) - spec.r0)
                    / std::f32::consts::TAU;
                t -= t.floor();
                let color = Self::sample_stops(&stops, t);
                let a = color.a as f32 / 255.0 * alpha * cov as f32 / 255.0;
                let pm = |c: u8| (c as f32 * a).round() as u8;
                {
                    let px = &mut layer.pixels_mut()[(y * w + x) as usize];
                    *px = PremultipliedColorU8::from_rgba(
                        pm(color.r), pm(color.g), pm(color.b),
                        (a * 255.0).round() as u8,
                    )
                    .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
                }
            }
        }
        match self.pixmap.as_mut() {
            Some(target) => {
                let paint = PixmapPaint {
                    opacity: 1.0,
                    blend_mode: self.state.composite.blend_mode(),
                    quality: FilterQuality::Bilinear,
                };
                target.draw_pixmap(0, 0, layer.as_ref(), &paint, SkTransform::identity(), None);
                true
            }
            None => false,
        }
    }

    fn sample_stops(stops: &[(f32, PaintColor)], t: f32) -> PaintColor {
        if t <= stops[0].0 {
            return stops[0].1;
        }
        for pair in stops.windows(2) {
            let (o0, c0) = pair[0];
            let (o1, c1) = pair[1];
            if t <= o1 {
                let k = if o1 > o0 { (t - o0) / (o1 - o0) } else { 0.0 };
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
                return PaintColor::new(mix(c0.r, c1.r), mix(c0.g, c1.g), mix(c0.b, c1.b), mix(c0.a, c1.a));
            }
        }
        stops[stops.len() - 1].1
    }

    fn geometry_mask_clipped(&self, path: &tiny_skia::Path, rule: CanvasFillRule) -> Option<Mask> {
        let mut mask = self.geometry_mask(path, rule)?;
        if let Some(clip) = &self.state.clip {
            for (a, b) in mask.data_mut().iter_mut().zip(clip.data().iter()) {
                *a = ((*a as u16 * *b as u16) / 255) as u8;
            }
        }
        Some(mask)
    }

    fn fill_geometry(&mut self, path: &tiny_skia::Path, rule: CanvasFillRule) -> bool {
        if let CanvasPaint::Conic(spec) = self.state.fill.clone() {
            let Some(mask) = self.geometry_mask_clipped(path, rule) else {
                return false;
            };
            let spec = spec.borrow().clone();
            return self.fill_conic(&spec, &mask);
        }
        if let CanvasPaint::Pattern(pattern) = self.state.fill.clone() {
            // Mask = clip ∩ geometry, then tile the pattern in
            // user space over the geometry bounds.
            let Some(mut mask) = self.geometry_mask(path, rule) else {
                return false;
            };
            if let Some(clip) = &self.state.clip {
                for (a, b) in mask.data_mut().iter_mut().zip(clip.data().iter()) {
                    *a = ((*a as u16 * *b as u16) / 255) as u8;
                }
            }
            return self.tile_pattern(&pattern, path.bounds(), &mask);
        }
        let Some(paint) = self.make_paint(&self.state.fill.clone()) else {
            return false;
        };
        let transform = self.state.transform;
        let clip = self.state.clip.clone();
        match self.pixmap.as_mut() {
            Some(target) => {
                target.fill_path(path, &paint, Self::sk_fill_rule(rule), transform, clip.as_ref());
                true
            }
            None => false,
        }
    }

    /// Rasterise a geometry path into a fresh alpha mask at
    /// bitmap size (CTM applied).
    fn geometry_mask(&self, path: &tiny_skia::Path, rule: CanvasFillRule) -> Option<Mask> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let mut mask = Mask::new(self.width, self.height)?;
        mask.fill_path(path, Self::sk_fill_rule(rule), true, self.state.transform);
        Some(mask)
    }

    /// Tile a pattern over `bounds` (user space) through
    /// `mask`, honouring repetition, CTM, alpha, composite,
    /// smoothing.
    fn tile_pattern(&mut self, pattern: &PatternSpec, bounds: SkRect, mask: &Mask) -> bool {
        let Some(tile) = Self::pixmap_from_straight(pattern.width, pattern.height, &pattern.rgba)
        else {
            return false;
        };
        let (tw, th) = (pattern.width as f32, pattern.height as f32);
        if tw <= 0.0 || th <= 0.0 {
            return false;
        }
        let xs: Vec<f32> = match pattern.repeat {
            PatternRepeat::Repeat | PatternRepeat::RepeatX => {
                let start = (bounds.left() / tw).floor() * tw;
                let mut v = Vec::new();
                let mut x = start;
                while x < bounds.right() && v.len() < 4096 {
                    v.push(x);
                    x += tw;
                }
                v
            }
            PatternRepeat::RepeatY | PatternRepeat::NoRepeat => vec![0.0],
        };
        let ys: Vec<f32> = match pattern.repeat {
            PatternRepeat::Repeat | PatternRepeat::RepeatY => {
                let start = (bounds.top() / th).floor() * th;
                let mut v = Vec::new();
                let mut y = start;
                while y < bounds.bottom() && v.len() < 4096 {
                    v.push(y);
                    y += th;
                }
                v
            }
            PatternRepeat::RepeatX | PatternRepeat::NoRepeat => vec![0.0],
        };
        let paint = PixmapPaint {
            opacity: self.state.global_alpha as f32,
            blend_mode: self.state.composite.blend_mode(),
            quality: if self.state.smoothing {
                FilterQuality::Bilinear
            } else {
                FilterQuality::Nearest
            },
        };
        let transform = self.state.transform;
        match self.pixmap.as_mut() {
            Some(target) => {
                let mut drew = false;
                for &ty in &ys {
                    for &tx in &xs {
                        target.draw_pixmap(
                            tx.round() as i32,
                            ty.round() as i32,
                            tile.as_ref(),
                            &paint,
                            transform,
                            Some(mask),
                        );
                        drew = true;
                    }
                }
                drew
            }
            None => false,
        }
    }

    fn stroke_settings(&self) -> Stroke {
        let dash = if self.state.dash.is_empty()
            || self.state.dash.iter().all(|v| *v == 0.0)
        {
            None
        } else {
            StrokeDash::new(
                self.state.dash.iter().map(|v| *v as f32).collect(),
                self.state.dash_offset as f32,
            )
        };
        Stroke {
            width: self.state.line_width as f32,
            miter_limit: self.state.miter_limit as f32,
            line_cap: match self.state.line_cap {
                CanvasLineCap::Butt => tiny_skia::LineCap::Butt,
                CanvasLineCap::Round => tiny_skia::LineCap::Round,
                CanvasLineCap::Square => tiny_skia::LineCap::Square,
            },
            line_join: match self.state.line_join {
                CanvasLineJoin::Miter => tiny_skia::LineJoin::Miter,
                CanvasLineJoin::Round => tiny_skia::LineJoin::Round,
                CanvasLineJoin::Bevel => tiny_skia::LineJoin::Bevel,
            },
            dash,
        }
    }

    fn stroke_built_path(&mut self, path: &tiny_skia::Path) -> bool {
        if let CanvasPaint::Conic(spec) = self.state.stroke.clone() {
            let Some(outline) = path.stroke(&self.stroke_settings(), 1.0) else {
                return false;
            };
            let Some(mask) = self.geometry_mask_clipped(&outline, CanvasFillRule::NonZero) else {
                return false;
            };
            let spec = spec.borrow().clone();
            return self.fill_conic(&spec, &mask);
        }
        if let CanvasPaint::Pattern(pattern) = self.state.stroke.clone() {
            // Stroke outline geometry, filled with the pattern.
            let Some(outline) = path.stroke(&self.stroke_settings(), 1.0) else {
                return false;
            };
            let Some(mut mask) = self.geometry_mask(&outline, CanvasFillRule::NonZero) else {
                return false;
            };
            if let Some(clip) = &self.state.clip {
                for (a, b) in mask.data_mut().iter_mut().zip(clip.data().iter()) {
                    *a = ((*a as u16 * *b as u16) / 255) as u8;
                }
            }
            return self.tile_pattern(&pattern, outline.bounds(), &mask);
        }
        let Some(paint) = self.make_paint(&self.state.stroke.clone()) else {
            return false;
        };
        let stroke = self.stroke_settings();
        let transform = self.state.transform;
        let clip = self.state.clip.clone();
        match self.pixmap.as_mut() {
            Some(target) => {
                target.stroke_path(path, &paint, &stroke, transform, clip.as_ref());
                true
            }
            None => false,
        }
    }

    pub fn fill_path(&mut self) {
        self.fill_path_rule(CanvasFillRule::NonZero);
    }

    pub fn fill_path_rule(&mut self, rule: CanvasFillRule) {
        let Some(path) = self.build_path() else {
            return;
        };
        self.with_source_layer(|s| s.fill_geometry(&path, rule));
    }

    pub fn stroke_path(&mut self) {
        let Some(path) = self.build_path() else {
            return;
        };
        self.with_source_layer(|s| s.stroke_built_path(&path));
    }

    /// `clip()`: intersect the clip mask with the current
    /// path (CTM at clip time, per spec).
    pub fn clip_path(&mut self, rule: CanvasFillRule) {
        let Some(path) = self.build_path() else {
            // Empty path clips everything away.
            if self.width > 0 && self.height > 0 {
                if let Some(mask) = Mask::new(self.width, self.height) {
                    self.state.clip = Some(mask);
                }
            }
            return;
        };
        if self.width == 0 || self.height == 0 {
            return;
        }
        match &mut self.state.clip {
            Some(mask) => {
                mask.intersect_path(&path, Self::sk_fill_rule(rule), true, self.state.transform);
            }
            None => {
                let mut mask = match Mask::new(self.width, self.height) {
                    Some(m) => m,
                    None => return,
                };
                mask.data_mut().fill(255);
                mask.intersect_path(&path, Self::sk_fill_rule(rule), true, self.state.transform);
                self.state.clip = Some(mask);
            }
        }
    }

    // --- point queries (user space; CTM ignored per spec) ---

    /// Flatten the current path to polygons (subpaths of
    /// points), curves subdivided.
    fn flattened_subpaths(&self) -> Vec<Vec<(f32, f32)>> {
        Self::flatten_segs(&self.path)
    }

    fn flatten_segs(segs: &[PathSeg]) -> Vec<Vec<(f32, f32)>> {
        let mut subpaths: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut current: Vec<(f32, f32)> = Vec::new();
        let mut start: Option<(f32, f32)> = None;
        let mut pen: Option<(f32, f32)> = None;
        for seg in segs {
            match *seg {
                PathSeg::MoveTo(x, y) => {
                    if current.len() > 1 {
                        subpaths.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    current.push((x, y));
                    start = Some((x, y));
                    pen = Some((x, y));
                }
                PathSeg::LineTo(x, y) => {
                    if pen.is_none() {
                        current.push((x, y));
                        start = Some((x, y));
                    } else {
                        current.push((x, y));
                    }
                    pen = Some((x, y));
                }
                PathSeg::QuadTo(cx, cy, x, y) => {
                    let p0 = pen.unwrap_or((cx, cy));
                    if pen.is_none() {
                        current.push(p0);
                        start = Some(p0);
                    }
                    for i in 1..=16 {
                        let t = i as f32 / 16.0;
                        let mt = 1.0 - t;
                        current.push((
                            mt * mt * p0.0 + 2.0 * mt * t * cx + t * t * x,
                            mt * mt * p0.1 + 2.0 * mt * t * cy + t * t * y,
                        ));
                    }
                    pen = Some((x, y));
                }
                PathSeg::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let p0 = pen.unwrap_or((c1x, c1y));
                    if pen.is_none() {
                        current.push(p0);
                        start = Some(p0);
                    }
                    for i in 1..=24 {
                        let t = i as f32 / 24.0;
                        let mt = 1.0 - t;
                        current.push((
                            mt * mt * mt * p0.0
                                + 3.0 * mt * mt * t * c1x
                                + 3.0 * mt * t * t * c2x
                                + t * t * t * x,
                            mt * mt * mt * p0.1
                                + 3.0 * mt * mt * t * c1y
                                + 3.0 * mt * t * t * c2y
                                + t * t * t * y,
                        ));
                    }
                    pen = Some((x, y));
                }
                PathSeg::Close => {
                    if let Some(s) = start {
                        current.push(s);
                        pen = Some(s);
                    }
                }
            }
        }
        if current.len() > 1 {
            subpaths.push(current);
        }
        subpaths
    }

    fn point_in_subpaths(subpaths: &[Vec<(f32, f32)>], x: f32, y: f32, rule: CanvasFillRule) -> bool {
        let mut winding: i32 = 0;
        let mut crossings: u32 = 0;
        for poly in subpaths {
            if poly.len() < 2 {
                continue;
            }
            for i in 0..poly.len() {
                let (x1, y1) = poly[i];
                let (x2, y2) = poly[(i + 1) % poly.len()];
                if y1 <= y {
                    if y2 > y {
                        let cross = (x2 - x1) * (y - y1) - (x - x1) * (y2 - y1);
                        if cross > 0.0 {
                            winding += 1;
                        }
                    }
                } else if y2 <= y {
                    let cross = (x2 - x1) * (y - y1) - (x - x1) * (y2 - y1);
                    if cross < 0.0 {
                        winding -= 1;
                    }
                }
                // Ray crossing (even-odd).
                if (y1 > y) != (y2 > y) {
                    let x_intersect = x1 + (y - y1) / (y2 - y1) * (x2 - x1);
                    if x < x_intersect {
                        crossings += 1;
                    }
                }
            }
        }
        match rule {
            CanvasFillRule::NonZero => winding != 0,
            CanvasFillRule::EvenOdd => crossings % 2 == 1,
        }
    }

    // --- Path2D segment API (M256) ---
    pub fn current_path(&self) -> Vec<PathSeg> { self.path.clone() }
    /// Run path-building ops against an external segment list
    /// (Path2D methods reuse the surface path machinery).
    pub fn edit_path(&mut self, segs: &mut Vec<PathSeg>, f: impl FnOnce(&mut Self)) {
        std::mem::swap(&mut self.path, segs);
        f(self);
        std::mem::swap(&mut self.path, segs);
    }
    pub fn fill_segs(&mut self, segs: &[PathSeg], rule: CanvasFillRule) {
        let Some(path) = self.build_path_from(segs) else { return };
        self.with_source_layer(|s| s.fill_geometry(&path, rule));
    }
    pub fn stroke_segs(&mut self, segs: &[PathSeg]) {
        let Some(path) = self.build_path_from(segs) else { return };
        self.with_source_layer(|s| s.stroke_built_path(&path));
    }
    pub fn clip_segs(&mut self, segs: &[PathSeg], rule: CanvasFillRule) {
        let saved = std::mem::replace(&mut self.path, segs.to_vec());
        self.clip_path(rule);
        self.path = saved;
    }
    pub fn is_point_in_segs(&self, segs: &[PathSeg], x: f32, y: f32, rule: CanvasFillRule) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        Self::point_in_subpaths(&Self::flatten_segs(segs), x, y, rule)
    }
    pub fn is_point_in_stroke_segs(&self, segs: &[PathSeg], x: f32, y: f32) -> bool {
        let saved_path = segs.to_vec();
        let Some(path) = self.build_path_from(&saved_path) else { return false };
        let mut settings = self.stroke_settings();
        settings.dash = None;
        let Some(outline) = path.stroke(&settings, 1.0) else { return false };
        let mut outline_segs: Vec<PathSeg> = Vec::new();
        for seg in outline.segments() {
            match seg {
                tiny_skia::PathSegment::MoveTo(p) => outline_segs.push(PathSeg::MoveTo(p.x, p.y)),
                tiny_skia::PathSegment::LineTo(p) => outline_segs.push(PathSeg::LineTo(p.x, p.y)),
                tiny_skia::PathSegment::QuadTo(c, p) => outline_segs.push(PathSeg::QuadTo(c.x, c.y, p.x, p.y)),
                tiny_skia::PathSegment::CubicTo(c1, c2, p) => outline_segs.push(PathSeg::CubicTo(c1.x, c1.y, c2.x, c2.y, p.x, p.y)),
                tiny_skia::PathSegment::Close => outline_segs.push(PathSeg::Close),
            }
        }
        Self::point_in_subpaths(&Self::flatten_segs(&outline_segs), x, y, CanvasFillRule::NonZero)
    }

    pub fn is_point_in_path(&self, x: f32, y: f32, rule: CanvasFillRule) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        Self::point_in_subpaths(&self.flattened_subpaths(), x, y, rule)
    }

    pub fn is_point_in_stroke(&self, x: f32, y: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let Some(path) = self.build_path() else {
            return false;
        };
        let mut settings = self.stroke_settings();
        settings.dash = None;
        let Some(outline) = path.stroke(&settings, 1.0) else {
            return false;
        };
        // Flatten the outline's segments back to polygons.
        let mut segs: Vec<PathSeg> = Vec::new();
        for seg in outline.segments() {
            match seg {
                tiny_skia::PathSegment::MoveTo(p) => segs.push(PathSeg::MoveTo(p.x, p.y)),
                tiny_skia::PathSegment::LineTo(p) => segs.push(PathSeg::LineTo(p.x, p.y)),
                tiny_skia::PathSegment::QuadTo(c, p) => {
                    segs.push(PathSeg::QuadTo(c.x, c.y, p.x, p.y))
                }
                tiny_skia::PathSegment::CubicTo(c1, c2, p) => {
                    segs.push(PathSeg::CubicTo(c1.x, c1.y, c2.x, c2.y, p.x, p.y))
                }
                tiny_skia::PathSegment::Close => segs.push(PathSeg::Close),
            }
        }
        Self::point_in_subpaths(
            &Self::flatten_segs(&segs),
            x,
            y,
            CanvasFillRule::NonZero,
        )
    }

    // --- images ---

    /// `drawImage`: blit a straight-RGBA source sub-rect into
    /// a dest rect under CTM/clip/alpha/composite/smoothing.
    /// Source rect is clipped to the image with the dest
    /// adjusted proportionally (spec). Negative dest sizes
    /// flip. Non-finite / zero source or dest size: no-op
    /// (zero source size is IndexSizeError at the binding).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image(
        &mut self,
        src_width: u32,
        src_height: u32,
        src_rgba: &[u8],
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        dx: f32,
        dy: f32,
        dw: f32,
        dh: f32,
    ) {
        self.with_source_layer(|s| {
            s.draw_image_inner(src_width, src_height, src_rgba, sx, sy, sw, sh, dx, dy, dw, dh)
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_image_inner(
        &mut self,
        src_width: u32,
        src_height: u32,
        src_rgba: &[u8],
        mut sx: f32,
        mut sy: f32,
        mut sw: f32,
        mut sh: f32,
        mut dx: f32,
        mut dy: f32,
        mut dw: f32,
        mut dh: f32,
    ) -> bool {
        if ![sx, sy, sw, sh, dx, dy, dw, dh]
            .iter()
            .all(|v| v.is_finite())
            || sw == 0.0
            || sh == 0.0
            || dw == 0.0
            || dh == 0.0
            || src_width == 0
            || src_height == 0
        {
            return false;
        }
        // Normalise negative source size (flip sampling).
        if sw < 0.0 {
            sx += sw;
            sw = -sw;
            dx += dw;
            dw = -dw;
        }
        if sh < 0.0 {
            sy += sh;
            sh = -sh;
            dy += dh;
            dh = -dh;
        }
        // Clip source rect to the image, adjusting dest.
        let scale_x = dw / sw;
        let scale_y = dh / sh;
        if sx < 0.0 {
            dx -= sx * scale_x;
            dw += sx * scale_x;
            sw += sx;
            sx = 0.0;
        }
        if sy < 0.0 {
            dy -= sy * scale_y;
            dh += sy * scale_y;
            sh += sy;
            sy = 0.0;
        }
        if sx + sw > src_width as f32 {
            let excess = sx + sw - src_width as f32;
            dw -= excess * scale_x;
            sw -= excess;
        }
        if sy + sh > src_height as f32 {
            let excess = sy + sh - src_height as f32;
            dh -= excess * scale_y;
            sh -= excess;
        }
        if sw <= 0.0 || sh <= 0.0 || dw == 0.0 || dh == 0.0 {
            return false;
        }
        let Some(src) = Self::pixmap_from_straight(src_width, src_height, src_rgba) else {
            return false;
        };
        // Map source pixels to dest: CTM ∘ translate(dx,dy) ∘
        // scale(dw/sw, dh/sh) ∘ translate(-sx,-sy). draw_pixmap
        // takes an integer origin plus a transform applied to
        // the pixmap rect, so fold everything into transform
        // with origin (0,0).
        let local = SkTransform::from_translate(dx, dy)
            .pre_concat(SkTransform::from_scale(dw / sw, dh / sh))
            .pre_concat(SkTransform::from_translate(-sx, -sy));
        let transform = self.state.transform.pre_concat(local);
        let paint = PixmapPaint {
            opacity: self.state.global_alpha as f32,
            blend_mode: self.state.composite.blend_mode(),
            quality: if self.state.smoothing {
                FilterQuality::Bilinear
            } else {
                FilterQuality::Nearest
            },
        };
        let clip = self.state.clip.clone();
        match self.pixmap.as_mut() {
            Some(target) => {
                target.draw_pixmap(0, 0, src.as_ref(), &paint, transform, clip.as_ref());
                true
            }
            None => false,
        }
    }

    /// `putImageData`: write straight-RGBA pixels directly,
    /// ignoring CTM/clip/alpha/composite (spec). `dirty` is
    /// the optional dirty rect in source coordinates.
    pub fn put_image_data(
        &mut self,
        width: u32,
        height: u32,
        rgba: &[u8],
        dx: i32,
        dy: i32,
        dirty: Option<(i32, i32, i32, i32)>,
    ) {
        let Some(target) = self.pixmap.as_mut() else {
            return;
        };
        let (mut dirty_x, mut dirty_y, mut dirty_w, mut dirty_h) =
            dirty.unwrap_or((0, 0, width as i32, height as i32));
        if dirty_w < 0 {
            dirty_x += dirty_w;
            dirty_w = -dirty_w;
        }
        if dirty_h < 0 {
            dirty_y += dirty_h;
            dirty_h = -dirty_h;
        }
        let x0 = dirty_x.max(0);
        let y0 = dirty_y.max(0);
        let x1 = (dirty_x + dirty_w).min(width as i32);
        let y1 = (dirty_y + dirty_h).min(height as i32);
        let pixels = target.pixels_mut();
        for sy in y0..y1 {
            let ty = dy as i64 + sy as i64;
            if ty < 0 || ty >= self.height as i64 {
                continue;
            }
            for sx in x0..x1 {
                let tx = dx as i64 + sx as i64;
                if tx < 0 || tx >= self.width as i64 {
                    continue;
                }
                let src_i = ((sy as usize) * (width as usize) + sx as usize) * 4;
                if src_i + 3 >= rgba.len() {
                    continue;
                }
                let (r, g, b, a) = (
                    rgba[src_i],
                    rgba[src_i + 1],
                    rgba[src_i + 2],
                    rgba[src_i + 3],
                );
                let pm = |c: u8| (c as u16 * a as u16 / 255) as u8;
                let dst_i = (ty as usize) * (self.width as usize) + tx as usize;
                if dst_i < pixels.len() {
                    pixels[dst_i] = PremultipliedColorU8::from_rgba(pm(r), pm(g), pm(b), a)
                        .unwrap_or_else(|| {
                            PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap()
                        });
                }
            }
        }
    }

    // --- text ---

    fn resolve_font(&mut self) -> Option<std::sync::Arc<fontdue::Font>> {
        let font = self.state.font.clone();
        if let Some((family, weight, italic, cached)) = &self.font_cache {
            if *family == font.family && *weight == font.weight && *italic == font.italic {
                return cached.clone();
            }
        }
        let loaded = Self::load_font(&font.family, font.weight, font.italic)
            .map(std::sync::Arc::new);
        self.font_cache = Some((font.family, font.weight, font.italic, loaded.clone()));
        loaded
    }

    /// Same system-font candidates as the page rasterizer.
    fn load_font(family: &str, weight: u16, italic: bool) -> Option<fontdue::Font> {
        let lower = family.to_ascii_lowercase();
        let bold = weight >= 600;
        let candidates: &[&str] = if lower.contains("mono") {
            if bold {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"]
            } else if italic {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf"]
            } else {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"]
            }
        } else if lower.contains("serif") && !lower.contains("sans") {
            if bold {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"]
            } else if italic {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf"]
            } else {
                &["/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"]
            }
        } else if bold && italic {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ]
        } else if bold {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            ]
        } else if italic {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ]
        } else {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            ]
        };
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
                {
                    return Some(font);
                }
            }
        }
        None
    }

    /// Advance width of `text` in the current font (real
    /// fontdue advances; 0.5em/char fallback when no font
    /// file resolves — the FallbackShaper rule).
    pub fn measure_text(&mut self, text: &str) -> f32 {
        self.measure_text_metrics(text).width
    }

    /// Width + bounding boxes from real glyph metrics
    /// (fontdue bounds; spacing state applied).
    pub fn measure_text_metrics(&mut self, text: &str) -> TextMetricsData {
        let size = self.state.font.size;
        let (ascent, descent) = self.font_metrics();
        let mut m = TextMetricsData {
            font_ascent: ascent,
            font_descent: -descent,
            ..Default::default()
        };
        let ls = self.state.letter_spacing as f32;
        let ws = self.state.word_spacing as f32;
        match self.resolve_font() {
            Some(font) => {
                let mut pen = 0.0f32;
                let mut min_x = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut max_ascent = 0.0f32;
                let mut max_descent = 0.0f32;
                for c in text.chars() {
                    let gm = font.metrics(c, size);
                    if gm.width > 0 {
                        min_x = min_x.min(pen + gm.xmin as f32);
                        max_x = max_x.max(pen + gm.xmin as f32 + gm.width as f32);
                        max_ascent = max_ascent.max(gm.ymin as f32 + gm.height as f32);
                        max_descent = max_descent.max(-(gm.ymin as f32));
                    }
                    pen += gm.advance_width + ls;
                    if c == ' ' {
                        pen += ws;
                    }
                }
                m.width = if text.is_empty() { 0.0 } else { pen - ls };
                if min_x.is_finite() {
                    m.actual_left = -min_x;
                    m.actual_right = max_x;
                    m.actual_ascent = max_ascent;
                    m.actual_descent = max_descent;
                }
            }
            None => {
                m.width = text.chars().count() as f32 * (size * 0.5 + ls);
                m.actual_right = m.width;
                m.actual_ascent = ascent;
                m.actual_descent = -descent;
            }
        }
        m
    }

    /// `(ascent, descent)` of the current font (descent ≤ 0).
    fn font_metrics(&mut self) -> (f32, f32) {
        let size = self.state.font.size;
        match self.resolve_font() {
            Some(font) => match font.horizontal_line_metrics(size) {
                Some(m) => (m.ascent, m.descent),
                None => (size * 0.8, -size * 0.2),
            },
            None => (size * 0.8, -size * 0.2),
        }
    }

    /// Shared fill/stroke text: render glyph coverage into a
    /// temp pixmap coloured by the paint, then blit under
    /// CTM/clip/alpha/composite. `max_width` condenses.
    fn draw_text(&mut self, text: &str, x: f32, y: f32, max_width: Option<f32>, stroke: bool) -> bool {
        if text.is_empty() || !x.is_finite() || !y.is_finite() {
            return false;
        }
        if let Some(mw) = max_width {
            if !mw.is_finite() || mw <= 0.0 {
                return false;
            }
        }
        let size = self.state.font.size;
        if size <= 0.0 {
            return false;
        }
        let width = self.measure_text(text);
        if width <= 0.0 {
            return false;
        }
        let (ascent, descent) = self.font_metrics();
        let baseline_offset = match self.state.text_baseline {
            TextBaseline::Alphabetic => 0.0,
            TextBaseline::Top => ascent,
            TextBaseline::Hanging => ascent * 0.8,
            TextBaseline::Middle => (ascent + descent) / 2.0,
            TextBaseline::Ideographic | TextBaseline::Bottom => descent,
        };
        let condense = match max_width {
            Some(mw) if width > mw => mw / width,
            _ => 1.0,
        };
        let drawn_width = width * condense;
        let rtl = self.state.direction == "rtl";
        let start_x = match self.state.text_align {
            TextAlign::Start => if rtl { x - drawn_width } else { x },
            TextAlign::End => if rtl { x } else { x - drawn_width },
            TextAlign::Left => x,
            TextAlign::Right => x - drawn_width,
            TextAlign::Center => x - drawn_width / 2.0,
        };
        let baseline_y = y + baseline_offset;

        // Temp pixmap in uncondensed text space; the blit
        // transform applies condense + translation + CTM.
        let pad = if stroke {
            (self.state.line_width.ceil() as i32).max(1)
        } else {
            1
        };
        let temp_w = (width.ceil() as i32 + pad * 2).max(1) as u32;
        let temp_h = ((ascent - descent).ceil() as i32 + pad * 2).max(1) as u32;
        if (temp_w as u64) * (temp_h as u64) > MAX_PIXELS {
            return false;
        }
        let Some(mut temp) = SkPixmap::new(temp_w, temp_h) else {
            return false;
        };
        // Glyph coverage mask.
        let mut coverage = vec![0u8; (temp_w as usize) * (temp_h as usize)];
        let Some(font) = self.resolve_font() else {
            return false;
        };
        let temp_baseline = pad as f32 + ascent;
        let mut pen = pad as f32;
        for ch in text.chars() {
            let (metrics, bitmap) = font.rasterize(ch, size);
            if metrics.width > 0 && metrics.height > 0 {
                let bx = (pen + metrics.xmin as f32).round() as i32;
                let by = (temp_baseline - metrics.ymin as f32 - metrics.height as f32).round()
                    as i32;
                for row in 0..metrics.height {
                    for col in 0..metrics.width {
                        let cov = bitmap[row * metrics.width + col];
                        if cov == 0 {
                            continue;
                        }
                        let tx = bx + col as i32;
                        let ty = by + row as i32;
                        if tx < 0 || ty < 0 || tx >= temp_w as i32 || ty >= temp_h as i32 {
                            continue;
                        }
                        let i = (ty as usize) * (temp_w as usize) + tx as usize;
                        coverage[i] = coverage[i].max(cov);
                    }
                }
            }
            pen += metrics.advance_width + self.state.letter_spacing as f32
                + if ch == ' ' { self.state.word_spacing as f32 } else { 0.0 };
        }
        if stroke {
            // Outline approximation: dilate coverage by the
            // line width (stamped offsets), keep the interior
            // hollow by subtracting the original coverage
            // scaled — simple ring: dilated minus eroded core
            // is overkill; dilated coverage with the fill
            // removed where coverage was full.
            let r = ((self.state.line_width / 2.0).ceil() as i32).max(1);
            let src = coverage.clone();
            for ty in 0..temp_h as i32 {
                for tx in 0..temp_w as i32 {
                    let mut best = 0u8;
                    for dy in -r..=r {
                        for dx in -r..=r {
                            if dx * dx + dy * dy > r * r + r {
                                continue;
                            }
                            let sx = tx + dx;
                            let sy = ty + dy;
                            if sx < 0 || sy < 0 || sx >= temp_w as i32 || sy >= temp_h as i32 {
                                continue;
                            }
                            best = best.max(src[(sy as usize) * (temp_w as usize) + sx as usize]);
                        }
                    }
                    let i = (ty as usize) * (temp_w as usize) + tx as usize;
                    // Ring: where the glyph was fully covered,
                    // the stroke interior stays empty unless
                    // the glyph is thinner than the stroke.
                    coverage[i] = if src[i] >= 250 && best >= 250 && r > 1 {
                        // Check if a fully-covered neighbourhood
                        // of radius r exists (deep interior).
                        let deep = (-r..=r).all(|dy| {
                            (-r..=r).all(|dx| {
                                let sx = tx + dx;
                                let sy = ty + dy;
                                sx >= 0
                                    && sy >= 0
                                    && sx < temp_w as i32
                                    && sy < temp_h as i32
                                    && src[(sy as usize) * (temp_w as usize) + sx as usize] >= 250
                            })
                        });
                        if deep {
                            0
                        } else {
                            best
                        }
                    } else {
                        best
                    };
                }
            }
        }
        // Colour the temp pixmap with the paint, masked by
        // coverage. Solid/gradient paint fills the temp rect
        // (shader coords shifted so gradient geometry lands
        // in user space); pattern tiles similarly.
        let paint_spec = if stroke {
            self.state.stroke.clone()
        } else {
            self.state.fill.clone()
        };
        // User-space origin of temp pixel (0,0) before CTM:
        let origin_x = start_x - pad as f32 * condense;
        let origin_y = baseline_y - temp_baseline;
        let mut painted = false;
        match &paint_spec {
            CanvasPaint::Pattern(pattern) => {
                if let Some(tile) =
                    Self::pixmap_from_straight(pattern.width, pattern.height, &pattern.rgba)
                {
                    let paint = PixmapPaint {
                        opacity: 1.0,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Nearest,
                    };
                    // Tile in user space: temp coords = user
                    // coords - origin (condense ignored for
                    // pattern phase — approximation).
                    let tw = pattern.width as i32;
                    let th = pattern.height as i32;
                    if tw > 0 && th > 0 {
                        painted = true;
                        let start_tx = ((origin_x / tw as f32).floor() as i32) * tw;
                        let start_ty = ((origin_y / th as f32).floor() as i32) * th;
                        let mut ty = start_ty;
                        while ty < origin_y as i32 + temp_h as i32 {
                            let mut tx = start_tx;
                            while tx < origin_x as i32 + temp_w as i32 {
                                temp.draw_pixmap(
                                    tx - origin_x.round() as i32,
                                    ty - origin_y.round() as i32,
                                    tile.as_ref(),
                                    &paint,
                                    SkTransform::identity(),
                                    None,
                                );
                                tx += tw;
                                if pattern.repeat == PatternRepeat::NoRepeat
                                    || pattern.repeat == PatternRepeat::RepeatY
                                {
                                    break;
                                }
                            }
                            ty += th;
                            if pattern.repeat == PatternRepeat::NoRepeat
                                || pattern.repeat == PatternRepeat::RepeatX
                            {
                                break;
                            }
                        }
                    }
                }
            }
            _ => {
                // Shift gradient geometry into temp space.
                let shifted = match &paint_spec {
                    CanvasPaint::Linear(g) | CanvasPaint::Radial(g) | CanvasPaint::Conic(g) => {
                        let mut spec = g.borrow().clone();
                        spec.x0 -= origin_x;
                        spec.x1 -= origin_x;
                        spec.y0 -= origin_y;
                        spec.y1 -= origin_y;
                        let cell = Rc::new(RefCell::new(spec));
                        if matches!(paint_spec, CanvasPaint::Linear(_)) {
                            CanvasPaint::Linear(cell)
                        } else if matches!(paint_spec, CanvasPaint::Conic(_)) {
                            // Conic text: solid first-stop
                            // approximation in temp space is
                            // avoided — use radial fold as the
                            // honest fallback, recorded M256.
                            CanvasPaint::Radial(cell)
                        } else {
                            CanvasPaint::Radial(cell)
                        }
                    }
                    other => other.clone(),
                };
                // Alpha/composite apply at blit time, not here.
                let saved_alpha = self.state.global_alpha;
                let saved_composite = self.state.composite;
                self.state.global_alpha = 1.0;
                self.state.composite = CompositeOp::SourceOver;
                let paint = self.make_paint(&shifted);
                self.state.global_alpha = saved_alpha;
                self.state.composite = saved_composite;
                if let Some(paint) = paint {
                    painted = true;
                    if let Some(rect) =
                        SkRect::from_xywh(0.0, 0.0, temp_w as f32, temp_h as f32)
                    {
                        temp.fill_rect(rect, &paint, SkTransform::identity(), None);
                    }
                }
            }
        }
        // Apply coverage as alpha multiplier (premultiplied).
        {
            let pixels = temp.pixels_mut();
            for (i, px) in pixels.iter_mut().enumerate() {
                let cov = coverage.get(i).copied().unwrap_or(0);
                if cov == 255 {
                    continue;
                }
                let scale = |c: u8| (c as u16 * cov as u16 / 255) as u8;
                *px = PremultipliedColorU8::from_rgba(
                    scale(px.red()),
                    scale(px.green()),
                    scale(px.blue()),
                    scale(px.alpha()),
                )
                .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
            }
        }
        let local = SkTransform::from_translate(origin_x, origin_y)
            .pre_concat(SkTransform::from_scale(condense, 1.0));
        let transform = self.state.transform.pre_concat(local);
        let paint = PixmapPaint {
            opacity: self.state.global_alpha as f32,
            blend_mode: self.state.composite.blend_mode(),
            quality: if self.state.smoothing {
                FilterQuality::Bilinear
            } else {
                FilterQuality::Nearest
            },
        };
        let clip = self.state.clip.clone();
        match self.pixmap.as_mut() {
            Some(target) => {
                target.draw_pixmap(0, 0, temp.as_ref(), &paint, transform, clip.as_ref());
                painted
            }
            None => false,
        }
    }

    pub fn fill_text(&mut self, text: &str, x: f32, y: f32, max_width: Option<f32>) {
        self.with_source_layer(|s| s.draw_text(text, x, y, max_width, false));
    }

    pub fn stroke_text(&mut self, text: &str, x: f32, y: f32, max_width: Option<f32>) {
        self.with_source_layer(|s| s.draw_text(text, x, y, max_width, true));
    }

    // --- pixel reads ---

    pub fn pixel(&self, x: u32, y: u32) -> Option<PaintColor> {
        let target = self.pixmap.as_ref()?;
        if x >= self.width || y >= self.height {
            return None;
        }
        let px = target.pixel(x, y)?;
        let c = px.demultiply();
        Some(PaintColor::new(c.red(), c.green(), c.blue(), c.alpha()))
    }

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

    pub fn to_decoded_image(&self) -> Rc<DecodedImage> {
        Rc::new(DecodedImage {
            width: self.width,
            height: self.height,
            rgba: self.straight_rgba(),
        })
    }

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
        assert_eq!(s.pixel(10, 10), None);
    }

    #[test]
    fn clear_rect_erases() {
        let mut s = red_surface();
        s.clear_rect(2.0, 2.0, 4.0, 4.0);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn translate_and_scale() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.translate(5.0, 0.0);
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(6, 1), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(0, 0, 0, 0)));
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.scale(2.0, 2.0);
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(4, 4), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn save_restore_restores_state() {
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.save();
        s.translate(5.0, 0.0);
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.set_line_width(5.0);
        s.set_global_alpha(0.5);
        s.restore();
        assert_eq!(s.line_width(), 1.0);
        assert_eq!(s.global_alpha(), 1.0);
        s.fill_rect(0.0, 0.0, 2.0, 2.0);
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(255, 0, 0, 255)));
        s.restore(); // empty stack no-op
    }

    #[test]
    fn ensure_size_resets_and_blanks() {
        let mut s = red_surface();
        assert!(s.ensure_size(20, 5));
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.fill_color(), PaintColor::BLACK);
        let mut s2 = red_surface();
        assert!(s2.ensure_size(10, 10));
        assert_eq!(s2.pixel(3, 3), Some(PaintColor::new(255, 0, 0, 255)));
    }

    #[test]
    fn oversized_and_zero() {
        assert!(CanvasSurface::new(100_000, 100_000).is_none());
        let s = CanvasSurface::new(0, 0).unwrap();
        assert_eq!(s.image_data(0, 0, 4, 4), Some(vec![0u8; 64]));
    }

    #[test]
    fn m206_canvas_budgets() {
        let s = red_surface();
        assert!(s.image_data(0, 0, u32::MAX, u32::MAX).is_none());
        assert_eq!(
            s.image_data(0, 0, 4096, 4096).map(|b| b.len()),
            Some(4096 * 4096 * 4)
        );
        assert_eq!(s.image_data(i32::MAX, i32::MIN, 2, 2), Some(vec![0u8; 16]));
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.move_to(0.0, 0.0);
        for i in 0..MAX_PATH_SEGMENTS + 100 {
            s.line_to(i as f32, 1.0);
        }
        s.close_path();
        assert_eq!(s.path_len(), MAX_PATH_SEGMENTS);
        assert_eq!(s.capped_path_segments(), 102);
        let mut s = CanvasSurface::new(10, 10).unwrap();
        for _ in 0..MAX_SAVE_DEPTH + 50 {
            s.save();
        }
        assert_eq!(s.capped_saves(), 50);
    }

    #[test]
    fn png_magic() {
        let png = red_surface().to_png_bytes();
        assert_eq!(&png[0..8], &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    }

    // --- M240 ---

    #[test]
    fn arc_and_ellipse_fill() {
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.begin_path();
        s.arc(20.0, 20.0, 10.0, 0.0, std::f32::consts::TAU, false);
        s.fill_path();
        assert_eq!(s.pixel(20, 20), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(2, 2), Some(PaintColor::new(0, 0, 0, 0)));
        // Half arc (right half): left side stays empty.
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.begin_path();
        s.arc(20.0, 20.0, 10.0, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2, false);
        s.close_path();
        s.fill_path();
        assert_eq!(s.pixel(25, 20).unwrap().b, 255);
        assert_eq!(s.pixel(15, 20), Some(PaintColor::new(0, 0, 0, 0)));
        // Ellipse wider than tall.
        let mut s = CanvasSurface::new(60, 40).unwrap();
        s.set_fill(PaintColor::new(0, 200, 0, 255));
        s.begin_path();
        s.ellipse(30.0, 20.0, 20.0, 5.0, 0.0, 0.0, std::f32::consts::TAU, false);
        s.fill_path();
        assert_eq!(s.pixel(45, 20).unwrap().g, 200);
        assert_eq!(s.pixel(30, 30), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn curves_rect_roundrect_arcto() {
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.begin_path();
        s.rect_path(5.0, 5.0, 10.0, 10.0);
        s.fill_path();
        assert_eq!(s.pixel(10, 10).unwrap().r, 255);
        s.begin_path();
        s.round_rect_path(20.0, 20.0, 16.0, 16.0, [(8.0, 8.0); 4]);
        s.fill_path();
        assert_eq!(s.pixel(28, 28).unwrap().r, 255);
        assert_eq!(s.pixel(20, 20), Some(PaintColor::new(0, 0, 0, 0)));
        // Quadratic + bezier blob.
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.begin_path();
        s.move_to(5.0, 35.0);
        s.quadratic_curve_to(20.0, 0.0, 35.0, 35.0);
        s.bezier_curve_to(25.0, 25.0, 15.0, 25.0, 5.0, 35.0);
        s.close_path();
        s.fill_path();
        assert_eq!(s.pixel(20, 22).unwrap().b, 255);
        // arcTo corner.
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_stroke(PaintColor::new(0, 200, 0, 255));
        s.set_line_width(3.0);
        s.begin_path();
        s.move_to(5.0, 35.0);
        s.arc_to(5.0, 5.0, 35.0, 5.0, 10.0);
        s.line_to(35.0, 5.0);
        s.stroke_path();
        assert!(s.pixel(8, 8).unwrap().g > 100);
        assert_eq!(s.pixel(5, 5), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn clip_and_evenodd() {
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.begin_path();
        s.rect_path(0.0, 0.0, 20.0, 40.0);
        s.clip_path(CanvasFillRule::NonZero);
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 40.0, 40.0);
        assert_eq!(s.pixel(10, 20).unwrap().r, 255);
        assert_eq!(s.pixel(30, 20), Some(PaintColor::new(0, 0, 0, 0)));
        // Even-odd donut: inner rect punches a hole.
        let mut s = CanvasSurface::new(40, 40).unwrap();
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.begin_path();
        s.rect_path(5.0, 5.0, 30.0, 30.0);
        s.rect_path(15.0, 15.0, 10.0, 10.0);
        s.fill_path_rule(CanvasFillRule::EvenOdd);
        assert_eq!(s.pixel(10, 10).unwrap().b, 255);
        assert_eq!(s.pixel(20, 20), Some(PaintColor::new(0, 0, 0, 0)));
        assert!(s.is_point_in_path(10.0, 10.0, CanvasFillRule::EvenOdd));
        assert!(!s.is_point_in_path(20.0, 20.0, CanvasFillRule::EvenOdd));
        assert!(s.is_point_in_path(20.0, 20.0, CanvasFillRule::NonZero));
    }

    #[test]
    fn line_style_dash_alpha_composite() {
        // Thick round-cap line.
        let mut s = CanvasSurface::new(40, 20).unwrap();
        s.set_stroke(PaintColor::new(255, 0, 0, 255));
        s.set_line_width(6.0);
        s.set_line_cap(CanvasLineCap::Round);
        s.begin_path();
        s.move_to(10.0, 10.0);
        s.line_to(30.0, 10.0);
        s.stroke_path();
        assert_eq!(s.pixel(8, 10).unwrap().r, 255); // round cap extends
        assert_eq!(s.pixel(20, 12).unwrap().r, 255);
        assert!(s.is_point_in_stroke(20.0, 12.0));
        assert!(!s.is_point_in_stroke(20.0, 18.0));
        // Dash: gap in the middle of the off segment.
        let mut s = CanvasSurface::new(60, 10).unwrap();
        s.set_stroke(PaintColor::new(0, 0, 255, 255));
        s.set_line_width(4.0);
        s.set_dash(vec![10.0, 10.0]);
        s.begin_path();
        s.move_to(0.0, 5.0);
        s.line_to(60.0, 5.0);
        s.stroke_path();
        assert_eq!(s.pixel(5, 5).unwrap().b, 255);
        assert_eq!(s.pixel(15, 5), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.pixel(25, 5).unwrap().b, 255);
        // globalAlpha halves.
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_global_alpha(0.5);
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        let a = s.pixel(5, 5).unwrap().a;
        assert!((120..=136).contains(&a), "alpha {a}");
        // destination-out erases.
        s.set_global_alpha(1.0);
        s.set_composite(CompositeOp::DestinationOut);
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(s.pixel(5, 5).unwrap().a, 0);
        // Invalid setters ignored.
        s.set_line_width(-2.0);
        assert_eq!(s.line_width(), 1.0);
        s.set_global_alpha(2.0);
        assert_eq!(s.global_alpha(), 1.0);
    }

    #[test]
    fn composite_modes_apply_to_whole_bitmap() {
        // `copy`: destination outside the drawn shape is
        // erased (transparent source), not preserved.
        let mut s = CanvasSurface::new(20, 20).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 20.0, 20.0);
        s.set_composite(CompositeOp::Copy);
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.fill_rect(5.0, 5.0, 10.0, 10.0);
        assert_eq!(s.pixel(10, 10), Some(PaintColor::new(0, 0, 255, 255)));
        assert_eq!(s.pixel(1, 1).unwrap().a, 0);
        // `destination-in`: only the overlap survives.
        let mut s = CanvasSurface::new(20, 20).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 20.0, 20.0);
        s.set_composite(CompositeOp::DestinationIn);
        s.set_fill(PaintColor::new(0, 0, 255, 255));
        s.fill_rect(5.0, 5.0, 10.0, 10.0);
        assert_eq!(s.pixel(10, 10), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(1, 1).unwrap().a, 0);
        // Clip bounds the erasure: outside the clip the
        // destination is preserved.
        let mut s = CanvasSurface::new(20, 20).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 20.0, 20.0);
        s.begin_path();
        s.rect_path(0.0, 0.0, 10.0, 20.0);
        s.clip_path(CanvasFillRule::NonZero);
        s.set_composite(CompositeOp::Copy);
        s.set_fill(PaintColor::new(0, 255, 0, 255));
        s.fill_rect(2.0, 2.0, 4.0, 4.0);
        assert_eq!(s.pixel(3, 3), Some(PaintColor::new(0, 255, 0, 255)));
        assert_eq!(s.pixel(8, 10).unwrap().a, 0); // inside clip, outside shape
        assert_eq!(s.pixel(15, 10), Some(PaintColor::new(255, 0, 0, 255))); // outside clip
        // A no-op draw (empty gradient) must not erase.
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        let grad = Rc::new(RefCell::new(GradientSpec {
            x0: 0.0,
            y0: 0.0,
            r0: 0.0,
            x1: 10.0,
            y1: 0.0,
            r1: 0.0,
            stops: Vec::new(),
        }));
        s.set_fill_paint(CanvasPaint::Linear(grad));
        s.set_composite(CompositeOp::Copy);
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(s.pixel(5, 5), Some(PaintColor::new(255, 0, 0, 255)));
    }

    #[test]
    fn gradients_and_pattern() {
        let mut s = CanvasSurface::new(40, 10).unwrap();
        let grad = Rc::new(RefCell::new(GradientSpec {
            x0: 0.0,
            y0: 0.0,
            r0: 0.0,
            x1: 40.0,
            y1: 0.0,
            r1: 0.0,
            stops: vec![
                (0.0, PaintColor::new(255, 0, 0, 255)),
                (1.0, PaintColor::new(0, 0, 255, 255)),
            ],
        }));
        s.set_fill_paint(CanvasPaint::Linear(grad));
        s.fill_rect(0.0, 0.0, 40.0, 10.0);
        assert!(s.pixel(1, 5).unwrap().r > 200);
        assert!(s.pixel(38, 5).unwrap().b > 200);
        // Gradient geometry follows CTM at paint time.
        let mut s = CanvasSurface::new(40, 10).unwrap();
        let grad = Rc::new(RefCell::new(GradientSpec {
            x0: 0.0,
            y0: 0.0,
            r0: 0.0,
            x1: 20.0,
            y1: 0.0,
            r1: 0.0,
            stops: vec![
                (0.0, PaintColor::new(255, 0, 0, 255)),
                (1.0, PaintColor::new(0, 0, 255, 255)),
            ],
        }));
        s.set_fill_paint(CanvasPaint::Linear(grad));
        s.translate(20.0, 0.0);
        s.fill_rect(0.0, 0.0, 20.0, 10.0);
        assert!(s.pixel(21, 5).unwrap().r > 200, "{:?}", s.pixel(21, 5));
        assert!(s.pixel(38, 5).unwrap().b > 200);
        // Radial.
        let mut s = CanvasSurface::new(40, 40).unwrap();
        let grad = Rc::new(RefCell::new(GradientSpec {
            x0: 20.0,
            y0: 20.0,
            r0: 0.0,
            x1: 20.0,
            y1: 20.0,
            r1: 20.0,
            stops: vec![
                (0.0, PaintColor::new(255, 255, 255, 255)),
                (1.0, PaintColor::new(0, 0, 0, 255)),
            ],
        }));
        s.set_fill_paint(CanvasPaint::Radial(grad));
        s.fill_rect(0.0, 0.0, 40.0, 40.0);
        assert!(s.pixel(20, 20).unwrap().r > 240);
        assert!(s.pixel(39, 39).unwrap().r < 20);
        // Pattern repeat + no-repeat.
        let pattern = Rc::new(PatternSpec {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 0, 255, 255, //
                0, 0, 255, 255, 255, 0, 0, 255,
            ],
            repeat: PatternRepeat::Repeat,
        });
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill_paint(CanvasPaint::Pattern(pattern));
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(s.pixel(0, 0).unwrap().r, 255);
        assert_eq!(s.pixel(1, 0).unwrap().b, 255);
        assert_eq!(s.pixel(4, 4).unwrap().r, 255);
        assert_eq!(s.pixel(5, 4).unwrap().b, 255);
        let pattern = Rc::new(PatternSpec {
            width: 2,
            height: 2,
            rgba: [255, 0, 0, 255].repeat(4),
            repeat: PatternRepeat::NoRepeat,
        });
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_fill_paint(CanvasPaint::Pattern(pattern));
        s.fill_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(s.pixel(1, 1).unwrap().r, 255);
        assert_eq!(s.pixel(5, 5), Some(PaintColor::new(0, 0, 0, 0)));
    }

    #[test]
    fn draw_image_and_put_image_data() {
        // 2x2 source: red, green / blue, white.
        let src: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let mut s = CanvasSurface::new(20, 20).unwrap();
        s.set_smoothing(false);
        s.draw_image(2, 2, &src, 0.0, 0.0, 2.0, 2.0, 4.0, 4.0, 8.0, 8.0);
        assert_eq!(s.pixel(5, 5), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(10, 5), Some(PaintColor::new(0, 255, 0, 255)));
        assert_eq!(s.pixel(5, 10), Some(PaintColor::new(0, 0, 255, 255)));
        assert_eq!(s.pixel(0, 0), Some(PaintColor::new(0, 0, 0, 0)));
        // Sub-rect source.
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.set_smoothing(false);
        s.draw_image(2, 2, &src, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 4.0, 4.0);
        assert_eq!(s.pixel(2, 2), Some(PaintColor::new(0, 255, 0, 255)));
        // putImageData ignores transform/alpha.
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.translate(5.0, 5.0);
        s.set_global_alpha(0.2);
        s.put_image_data(2, 2, &src, 1, 1, None);
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(s.pixel(2, 2), Some(PaintColor::new(255, 255, 255, 255)));
        // Dirty rect.
        let mut s = CanvasSurface::new(10, 10).unwrap();
        s.put_image_data(2, 2, &src, 0, 0, Some((1, 1, 1, 1)));
        assert_eq!(s.pixel(0, 0), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.pixel(1, 1), Some(PaintColor::new(255, 255, 255, 255)));
    }

    #[test]
    fn text_measure_and_fill() {
        let mut s = CanvasSurface::new(120, 40).unwrap();
        s.set_font(CanvasFont {
            size: 20.0,
            family: "sans-serif".to_string(),
            weight: 400,
            italic: false,
            raw: "20px sans-serif".to_string(),
        });
        let w = s.measure_text("Hello");
        assert!(w > 30.0 && w < 90.0, "width {w}");
        assert_eq!(s.measure_text(""), 0.0);
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_text("Hello", 5.0, 28.0, None);
        let mut red = 0;
        for y in 0..40 {
            for x in 0..120 {
                if s.pixel(x, y).map(|c| c.r > 150 && c.a > 100).unwrap_or(false) {
                    red += 1;
                }
            }
        }
        assert!(red > 50, "red pixels {red}");
        // strokeText draws something.
        let mut s = CanvasSurface::new(120, 40).unwrap();
        s.set_font(CanvasFont {
            size: 20.0,
            family: "sans-serif".to_string(),
            weight: 400,
            italic: false,
            raw: "20px sans-serif".to_string(),
        });
        s.set_stroke(PaintColor::new(0, 0, 255, 255));
        s.stroke_text("Hi", 5.0, 28.0, None);
        let mut blue = 0;
        for y in 0..40 {
            for x in 0..120 {
                if s.pixel(x, y).map(|c| c.b > 100 && c.a > 50).unwrap_or(false) {
                    blue += 1;
                }
            }
        }
        assert!(blue > 10, "blue pixels {blue}");
    }

    #[test]
    fn transform_matrix_ops_and_reset() {
        let mut s = CanvasSurface::new(20, 20).unwrap();
        s.transform(1.0, 0.0, 0.0, 1.0, 5.0, 3.0);
        assert_eq!(s.transform_components(), (1.0, 0.0, 0.0, 1.0, 5.0, 3.0));
        s.transform(2.0, 0.0, 0.0, 2.0, 0.0, 0.0);
        assert_eq!(s.transform_components(), (2.0, 0.0, 0.0, 2.0, 5.0, 3.0));
        s.set_transform(1.0, 0.0, 0.0, 1.0, 1.0, 1.0);
        assert_eq!(s.transform_components(), (1.0, 0.0, 0.0, 1.0, 1.0, 1.0));
        s.reset_transform();
        assert_eq!(s.transform_components(), (1.0, 0.0, 0.0, 1.0, 0.0, 0.0));
        s.set_fill(PaintColor::new(255, 0, 0, 255));
        s.fill_rect(0.0, 0.0, 5.0, 5.0);
        s.reset();
        assert_eq!(s.pixel(2, 2), Some(PaintColor::new(0, 0, 0, 0)));
        assert_eq!(s.fill_color(), PaintColor::BLACK);
    }
}
