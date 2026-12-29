//! Display-list construction for Veyra Core (Milestone 4).
//!
//! A display list is a flat, ordered sequence of paint operations
//! built fresh from the layout tree. Geometry is NOT stored in DOM or
//! layout nodes; the list is rebuilt when dirty (see `PaintEngine`).
//!
//! Paint order follows CSS 2.1 Appendix E, simplified for what M3
//! layout produces:
//!
//! 1. Root/canvas background (html/body propagation — see
//!    [`build_display_list`]).
//! 2. Stacking contexts with negative z-index (z-index order, then
//!    tree order).
//! 3. In-flow, non-positioned block-level descendants: box shadows
//!    (outer, before the background), backgrounds, borders.
//! 4. Floats — M3 has none, skipped.
//! 5. Inline-level descendants: inline backgrounds/borders, then
//!    text runs (a text-shadow is emitted as a separate offset Text
//!    item before the main run).
//! 6. Positioned descendants with z-index auto/0, in tree order
//!    (non-positioned stacking contexts — opacity/transform — paint
//!    here too, per CSS).
//! 7. Stacking contexts with positive z-index.
//!
//! A stacking context is created by: a positioned element with
//! z-index != auto; `opacity` < 1; a non-`none` `transform`;
//! `position: fixed`.
//!
//! Limitations (M4, documented honestly):
//!
//! - `display: inline` backgrounds/borders are painted per line
//!   fragment, using only the *innermost* element's style; an outer
//!   `<span>` wrapping an inner `<span>` with a background paints
//!   only the inner background.
//! - `border-radius` stores one radius per corner (no elliptical
//!   radii — `10px / 20px` is dropped by the style layer); a
//!   percentage radius resolves against the border-box *width*.
//! - `border-width` is a single value for all four sides (M2), so
//!   paint draws the same width on every side.
//! - Box-shadow blur is recorded in the display list but the
//!   tiny-skia rasterizer draws a solid offset rect (no blur filter
//!   exists in tiny-skia 0.11); inset shadows are recorded but
//!   skipped by the rasterizer.

use std::collections::HashMap;
use std::rc::Rc;

use veyra_core::VeyraUrl;
use veyra_css::{CssValue, LengthUnit};
use veyra_dom::NodeRef;
use veyra_resource::DecodedImage;
use veyra_layout::lengths::{
    border_width, font_family, resolve_font_size, resolve_font_weight, resolve_length,
};
use veyra_layout::{
    Display, LayoutNode, LayoutRect, LayoutSize, LayoutTree, Position, TextMeasurer,
};
use veyra_style::{ComputedStyle, PropertyId};

use crate::text::{FallbackShaper, TextShaper};

/// An RGBA colour with 8-bit channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PaintColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl PaintColor {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        PaintColor { r, g, b, a }
    }

    pub const TRANSPARENT: PaintColor = PaintColor::new(0, 0, 0, 0);
    pub const WHITE: PaintColor = PaintColor::new(255, 255, 255, 255);
    pub const BLACK: PaintColor = PaintColor::new(0, 0, 0, 255);

    pub fn from_css(c: &veyra_css::Color) -> PaintColor {
        PaintColor {
            r: c.r,
            g: c.g,
            b: c.b,
            a: (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }
}

/// One radius per corner, in CSS px (elliptical radii are not
/// supported in M4 — see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRadii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl CornerRadii {
    pub const ZERO: CornerRadii = CornerRadii {
        top_left: 0.0,
        top_right: 0.0,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };

    pub fn is_zero(&self) -> bool {
        self.top_left == 0.0
            && self.top_right == 0.0
            && self.bottom_right == 0.0
            && self.bottom_left == 0.0
    }

    /// Clamp so adjacent radii never overlap: per CSS Backgrounds 3
    /// §5.5, compute a single scale factor `f = min(1, w/(tl+tr),
    /// h/(tr+br), w/(br+bl), h/(bl+tl))` and scale every radius by it.
    pub fn clamped(self, width: f32, height: f32) -> CornerRadii {
        if self.is_zero() || width <= 0.0 || height <= 0.0 {
            return self;
        }
        let mut f = 1.0f32;
        let sums = [
            (self.top_left + self.top_right, width),
            (self.top_right + self.bottom_right, height),
            (self.bottom_right + self.bottom_left, width),
            (self.bottom_left + self.top_left, height),
        ];
        for (sum, side) in sums {
            if sum > side && sum > 0.0 {
                f = f.min(side / sum);
            }
        }
        if f >= 1.0 {
            return self;
        }
        CornerRadii {
            top_left: self.top_left * f,
            top_right: self.top_right * f,
            bottom_right: self.bottom_right * f,
            bottom_left: self.bottom_left * f,
        }
    }
}

/// A box-shadow / text-shadow (first shadow only in M4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: PaintColor,
    pub inset: bool,
}

impl Shadow {
    pub fn outer(offset_x: f32, offset_y: f32, blur: f32, spread: f32, color: PaintColor) -> Self {
        Shadow {
            offset_x,
            offset_y,
            blur,
            spread,
            color,
            inset: false,
        }
    }
}

/// What a glyph id means. The rasterizer must know the origin:
/// a font-specific glyph *index* interpreted as a code point
/// renders the wrong glyph (or nothing) — that was the M4 bug fixed
/// after Milestone 4 (see `docs/PAINT_EVALUATION.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphId {
    /// Unicode code point (runs shaped by [`FallbackShaper`]).
    CodePoint(char),
    /// Font-specific glyph index (runs shaped by
    /// `ShapedTextShaper` / rustybuzz). Only meaningful together
    /// with the exact font file recorded in [`TextRun::font_path`].
    Index(u32),
}

/// One shaped glyph in a text run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    /// Glyph id plus its origin (see [`GlyphId`]).
    pub glyph_id: GlyphId,
    /// Absolute x of the glyph origin (left edge at the baseline).
    pub x: f32,
    /// Absolute y of the baseline.
    pub y: f32,
    /// Horizontal advance in CSS px.
    pub advance: f32,
}

/// A shaped run of text on one line fragment.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub glyphs: Vec<ShapedGlyph>,
    pub font_size: f32,
    pub font_family: String,
    pub font_weight: u16,
    pub color: PaintColor,
    /// Absolute y of the alphabetic baseline.
    pub baseline: f32,
    /// Path of the exact font file the shaper used for this run
    /// (`Some` for `ShapedTextShaper` runs resolved from a file on
    /// disk, `None` for fallback-shaped runs and for faces fontdb
    /// holds only in memory). The rasterizer loads this exact file
    /// for [`GlyphId::Index`] glyphs, so the indices mean the same
    /// thing they meant at shape time; if the file cannot be
    /// loaded it falls back to the family/weight-resolved font and
    /// counts the fallback (see `TinySkiaRasterizer`).
    pub font_path: Option<String>,
}

/// Border line style (the display list records the real style; the
/// M4 rasterizer draws dotted/dashed/double/groove/ridge/inset/
/// outset as solid lines with the border colour — documented).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    Hidden,
    Solid,
    Dotted,
    Dashed,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

impl BorderStyle {
    pub fn from_keyword(k: &str) -> BorderStyle {
        match k {
            "hidden" => BorderStyle::Hidden,
            "solid" => BorderStyle::Solid,
            "dotted" => BorderStyle::Dotted,
            "dashed" => BorderStyle::Dashed,
            "double" => BorderStyle::Double,
            "groove" => BorderStyle::Groove,
            "ridge" => BorderStyle::Ridge,
            "inset" => BorderStyle::Inset,
            "outset" => BorderStyle::Outset,
            _ => BorderStyle::None,
        }
    }

    pub fn paints(&self) -> bool {
        !matches!(self, BorderStyle::None | BorderStyle::Hidden)
    }
}

/// A 2D affine transform, CSS matrix order (a b c d e f):
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Transform {
    pub fn identity() -> Self {
        Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn translate(tx: f32, ty: f32) -> Self {
        Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub fn scale(sx: f32, sy: f32) -> Self {
        Transform {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn rotate(radians: f32) -> Self {
        let (s, c) = radians.sin_cos();
        Transform {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn is_identity(&self) -> bool {
        *self == Transform::identity()
    }

    /// Matrix product `self * other`: applying `other` first, then
    /// `self`. CSS lists transform functions left-to-right and the
    /// combined matrix is the product in that order.
    pub fn multiply(&self, other: &Transform) -> Transform {
        Transform {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// Wrap the transform in a `transform-origin`: points are
    /// translated so the origin is at (0,0), transformed, then
    /// translated back: `T(origin) * self * T(-origin)`.
    pub fn with_origin(&self, ox: f32, oy: f32) -> Transform {
        Transform::translate(ox, oy)
            .multiply(self)
            .multiply(&Transform::translate(-ox, -oy))
    }

    /// Parse a computed `transform` value. `font_size` is the
    /// element's font size (for `em` lengths); percentages in
    /// `translate` resolve against the border box. `none` and
    /// unparseable values yield the identity transform.
    pub fn parse(value: &CssValue, font_size: f32, border_box: LayoutRect) -> Transform {
        if let CssValue::Keyword(k) = value {
            if k == "none" {
                return Transform::identity();
            }
            return Transform::identity();
        }
        let fns: &[CssValue] = match value {
            CssValue::Function(_, _) => std::slice::from_ref(value),
            CssValue::List(items) => items,
            _ => return Transform::identity(),
        };
        let viewport = LayoutSize::new(border_box.width, border_box.height);
        let mut acc = Transform::identity();
        for f in fns {
            let CssValue::Function(name, args) = f else {
                continue;
            };
            let len = |v: &CssValue, pct_base: f32| -> f32 {
                resolve_length(v, font_size, font_size, viewport, Some(pct_base)).unwrap_or(0.0)
            };
            let num = |v: &CssValue| -> f32 {
                match v {
                    CssValue::Number(n) => *n as f32,
                    _ => 0.0,
                }
            };
            let angle = |v: &CssValue| -> f32 {
                match v {
                    CssValue::Length(n, LengthUnit::Other(u)) => {
                        let n = *n as f32;
                        match u.to_ascii_lowercase().as_str() {
                            "grad" => n * std::f32::consts::PI / 200.0,
                            "rad" => n,
                            "turn" => n * 2.0 * std::f32::consts::PI,
                            _ => n.to_radians(), // deg and anything else
                        }
                    }
                    CssValue::Number(n) => *n as f32,
                    _ => 0.0,
                }
            };
            let m = match name.as_str() {
                "translate" => {
                    let tx = args.first().map(|v| len(v, border_box.width)).unwrap_or(0.0);
                    let ty = args.get(1).map(|v| len(v, border_box.height)).unwrap_or(0.0);
                    Transform::translate(tx, ty)
                }
                "translatex" => {
                    Transform::translate(args.first().map(|v| len(v, border_box.width)).unwrap_or(0.0), 0.0)
                }
                "translatey" => {
                    Transform::translate(0.0, args.first().map(|v| len(v, border_box.height)).unwrap_or(0.0))
                }
                "scale" => {
                    let sx = args.first().map(num).unwrap_or(1.0);
                    let sy = args.get(1).map(num).unwrap_or(sx);
                    Transform::scale(sx, sy)
                }
                "scalex" => Transform::scale(args.first().map(num).unwrap_or(1.0), 1.0),
                "scaley" => Transform::scale(1.0, args.first().map(num).unwrap_or(1.0)),
                "rotate" => Transform::rotate(args.first().map(angle).unwrap_or(0.0)),
                "skewx" => {
                    let t = args.first().map(angle).unwrap_or(0.0).tan();
                    Transform { a: 1.0, b: 0.0, c: t, d: 1.0, e: 0.0, f: 0.0 }
                }
                "skewy" => {
                    let t = args.first().map(angle).unwrap_or(0.0).tan();
                    Transform { a: 1.0, b: t, c: 0.0, d: 1.0, e: 0.0, f: 0.0 }
                }
                "matrix" => {
                    if args.len() == 6 {
                        Transform {
                            a: num(&args[0]),
                            b: num(&args[1]),
                            c: num(&args[2]),
                            d: num(&args[3]),
                            e: num(&args[4]),
                            f: num(&args[5]),
                        }
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            acc = acc.multiply(&m);
        }
        acc
    }
}

/// One paint operation.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// Filled rect (background colour). `radii` may be non-zero.
    Background {
        rect: LayoutRect,
        color: PaintColor,
        radii: CornerRadii,
    },
    /// Border around `rect` (one width/style/colour for all sides).
    Border {
        rect: LayoutRect,
        width: f32,
        style: BorderStyle,
        color: PaintColor,
        radii: CornerRadii,
    },
    /// Box shadow. Inset shadows are recorded here but skipped by
    /// the M4 rasterizer; blur is recorded but drawn solid.
    BoxShadow {
        rect: LayoutRect,
        shadow: Shadow,
        radii: CornerRadii,
    },
    /// Shaped text. `shadow` is always `None` in M4: a text-shadow
    /// is emitted as a separate offset Text item before the main run
    /// (see the module docs); the field is kept for API stability.
    Text {
        run: TextRun,
        shadow: Option<Shadow>,
    },
    /// Placeholder for content paint cannot decode in M4
    /// (`<img>` elements and `background-image: url(...)`).
    ImagePlaceholder {
        rect: LayoutRect,
        label: String,
    },
    /// A decoded image (M8): `<img>` scaled to `rect`
    /// (`repeat: false`) or a `background-image` tiled at natural
    /// size from the rect's top-left (`repeat: true`). The
    /// `DecodedImage` is reference-counted and shared with the
    /// engine's image cache — the display list never owns pixels.
    Image {
        rect: LayoutRect,
        image: Rc<DecodedImage>,
        repeat: bool,
    },
    PushClip {
        rect: LayoutRect,
    },
    PopClip,
    PushOpacity {
        opacity: f32,
    },
    PopOpacity,
    PushTransform {
        transform: Transform,
    },
    PopTransform,
}

impl DisplayItem {
    /// Short kind name, used by [`DisplayList::count_kind`].
    pub fn kind(&self) -> &'static str {
        match self {
            DisplayItem::Background { .. } => "Background",
            DisplayItem::Border { .. } => "Border",
            DisplayItem::BoxShadow { .. } => "BoxShadow",
            DisplayItem::Text { .. } => "Text",
            DisplayItem::ImagePlaceholder { .. } => "ImagePlaceholder",
            DisplayItem::Image { .. } => "Image",
            DisplayItem::PushClip { .. } => "PushClip",
            DisplayItem::PopClip => "PopClip",
            DisplayItem::PushOpacity { .. } => "PushOpacity",
            DisplayItem::PopOpacity => "PopOpacity",
            DisplayItem::PushTransform { .. } => "PushTransform",
            DisplayItem::PopTransform => "PopTransform",
        }
    }

    /// The smallest rect this item paints, in page coordinates
    /// (`None` for markers and for items with no paint area).
    /// Used by the compositor to compute layer bounds. Text uses
    /// the glyph extents with the run's font size as the height
    /// (baseline − size .. baseline); box shadows are outset by
    /// their offset + spread so the shadow stays inside the layer.
    pub fn paint_rect(&self) -> Option<LayoutRect> {
        match self {
            DisplayItem::Background { rect, .. }
            | DisplayItem::Border { rect, .. }
            | DisplayItem::ImagePlaceholder { rect, .. }
            | DisplayItem::Image { rect, .. } => Some(*rect),
            DisplayItem::BoxShadow { rect, shadow, .. } => Some(LayoutRect::new(
                rect.x + shadow.offset_x.min(0.0) - shadow.spread,
                rect.y + shadow.offset_y.min(0.0) - shadow.spread,
                rect.width + shadow.offset_x.abs() + 2.0 * shadow.spread,
                rect.height + shadow.offset_y.abs() + 2.0 * shadow.spread,
            )),
            DisplayItem::Text { run, .. } => {
                if run.glyphs.is_empty() {
                    return None;
                }
                let mut x0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                for g in &run.glyphs {
                    x0 = x0.min(g.x);
                    x1 = x1.max(g.x + g.advance);
                }
                Some(LayoutRect::new(
                    x0,
                    run.baseline - run.font_size,
                    (x1 - x0).max(0.0),
                    run.font_size,
                ))
            }
            DisplayItem::PushClip { rect } => Some(*rect),
            _ => None,
        }
    }

    /// A copy of this item shifted by `(dx, dy)`. Rects, glyph
    /// positions and baselines move; `PushTransform` matrices are
    /// left unchanged (the compositor applies them at blit time,
    /// in page coordinates); shadow offsets stay relative to their
    /// rect, which itself is translated.
    pub fn translated(&self, dx: f32, dy: f32) -> DisplayItem {
        let shift = |r: LayoutRect| LayoutRect::new(r.x + dx, r.y + dy, r.width, r.height);
        match self {
            DisplayItem::Background { rect, color, radii } => DisplayItem::Background {
                rect: shift(*rect),
                color: *color,
                radii: *radii,
            },
            DisplayItem::Border { rect, width, style, color, radii } => DisplayItem::Border {
                rect: shift(*rect),
                width: *width,
                style: *style,
                color: *color,
                radii: *radii,
            },
            DisplayItem::BoxShadow { rect, shadow, radii } => DisplayItem::BoxShadow {
                rect: shift(*rect),
                shadow: *shadow,
                radii: *radii,
            },
            DisplayItem::Text { run, shadow } => {
                let glyphs = run
                    .glyphs
                    .iter()
                    .map(|g| ShapedGlyph {
                        x: g.x + dx,
                        y: g.y + dy,
                        ..*g
                    })
                    .collect();
                DisplayItem::Text {
                    run: TextRun {
                        glyphs,
                        baseline: run.baseline + dy,
                        ..run.clone()
                    },
                    shadow: *shadow,
                }
            }
            DisplayItem::ImagePlaceholder { rect, label } => DisplayItem::ImagePlaceholder {
                rect: shift(*rect),
                label: label.clone(),
            },
            DisplayItem::Image {
                rect,
                image,
                repeat,
            } => DisplayItem::Image {
                rect: shift(*rect),
                image: image.clone(),
                repeat: *repeat,
            },
            DisplayItem::PushClip { rect } => DisplayItem::PushClip { rect: shift(*rect) },
            DisplayItem::PopClip => DisplayItem::PopClip,
            DisplayItem::PushOpacity { opacity } => DisplayItem::PushOpacity { opacity: *opacity },
            DisplayItem::PopOpacity => DisplayItem::PopOpacity,
            DisplayItem::PushTransform { transform } => DisplayItem::PushTransform {
                transform: *transform,
            },
            DisplayItem::PopTransform => DisplayItem::PopTransform,
        }
    }
}

/// The ordered paint operations for one frame, plus the viewport
/// size they were built for.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
    pub size: LayoutSize,
}

impl DisplayList {
    pub fn new(size: LayoutSize) -> Self {
        DisplayList {
            items: Vec::new(),
            size,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn count_kind(&self, kind: &str) -> usize {
        self.items.iter().filter(|i| i.kind() == kind).count()
    }

    /// A copy of this list with every item shifted by `(dx, dy)`
    /// and the given size. The compositor uses it to rasterize one
    /// layer in layer-local coordinates (shift = −layer bounds
    /// origin, size = layer bounds size).
    pub fn translated(&self, dx: f32, dy: f32, size: LayoutSize) -> DisplayList {
        DisplayList {
            items: self.items.iter().map(|i| i.translated(dx, dy)).collect(),
            size,
        }
    }
}

// ---------------------------------------------------------------------
// Style helpers
// ---------------------------------------------------------------------

fn style_color(style: &ComputedStyle, name: &str) -> Option<PaintColor> {
    match style.get_str(name) {
        Some(CssValue::Color(c)) => Some(PaintColor::from_css(c)),
        _ => None,
    }
}

fn style_keyword<'a>(style: &'a ComputedStyle, name: &str) -> Option<&'a str> {
    match style.get_str(name) {
        Some(CssValue::Keyword(k)) => Some(k.as_str()),
        _ => None,
    }
}

fn style_number(style: &ComputedStyle, name: &str) -> Option<f32> {
    match style.get_str(name) {
        Some(CssValue::Number(n)) => Some(*n as f32),
        _ => None,
    }
}

fn font_size_of(style: &ComputedStyle) -> f32 {
    resolve_font_size(style, 16.0, 16.0)
}

/// Resolve one corner radius from the computed style. Percentages
/// resolve against the border-box width (M4 approximation — see the
/// module docs).
fn resolve_radius(style: &ComputedStyle, prop: PropertyId, border_box: LayoutRect) -> f32 {
    let Some(v) = style.get(prop) else {
        return 0.0;
    };
    resolve_length(
        v,
        font_size_of(style),
        16.0,
        LayoutSize::new(border_box.width, border_box.height),
        Some(border_box.width),
    )
    .unwrap_or(0.0)
    .max(0.0)
}

fn resolve_radii(style: &ComputedStyle, border_box: LayoutRect) -> CornerRadii {
    CornerRadii {
        top_left: resolve_radius(style, PropertyId::BorderTopLeftRadius, border_box),
        top_right: resolve_radius(style, PropertyId::BorderTopRightRadius, border_box),
        bottom_right: resolve_radius(style, PropertyId::BorderBottomRightRadius, border_box),
        bottom_left: resolve_radius(style, PropertyId::BorderBottomLeftRadius, border_box),
    }
    .clamped(border_box.width, border_box.height)
}

/// Parse the first shadow from a `box-shadow` / `text-shadow`
/// value. Returns `None` for `none`, missing offsets, or an
/// unparseable value. `allow_spread_inset` is true for box-shadow
/// only. `default_color` is used when no colour is given (CSS: the
/// element's `color`).
fn parse_shadow(
    value: &CssValue,
    font_size: f32,
    border_box: LayoutRect,
    allow_spread_inset: bool,
    default_color: PaintColor,
) -> Option<Shadow> {
    let items: &[CssValue] = match value {
        CssValue::Keyword(k) if k == "none" => return None,
        CssValue::List(items) => items,
        single => std::slice::from_ref(single),
    };
    let viewport = LayoutSize::new(border_box.width, border_box.height);
    let mut lengths: Vec<f32> = Vec::new();
    let mut color = default_color;
    let mut inset = false;
    for item in items {
        match item {
            CssValue::Color(c) => color = PaintColor::from_css(c),
            CssValue::Keyword(k) if k == "inset" && allow_spread_inset => inset = true,
            CssValue::Length(..) | CssValue::Percentage(_) | CssValue::Number(_) => {
                if let Some(px) =
                    resolve_length(item, font_size, 16.0, viewport, Some(border_box.width))
                {
                    lengths.push(px);
                }
            }
            _ => return None,
        }
    }
    if lengths.len() < 2 {
        return None;
    }
    let max_lengths = if allow_spread_inset { 4 } else { 3 };
    if lengths.len() > max_lengths {
        return None;
    }
    Some(Shadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        spread: if allow_spread_inset {
            lengths.get(3).copied().unwrap_or(0.0)
        } else {
            0.0
        },
        color,
        inset,
    })
}

/// Resolve `transform-origin` to an absolute point inside the
/// border box. Default `50% 50%`.
fn resolve_origin(style: &ComputedStyle, border_box: LayoutRect) -> (f32, f32) {
    let font_size = font_size_of(style);
    let viewport = LayoutSize::new(border_box.width, border_box.height);
    let resolve_axis = |v: &CssValue, size: f32, horiz: bool| -> f32 {
        match v {
            CssValue::Keyword(k) => match k.as_str() {
                "left" | "top" => 0.0,
                "center" => size * 0.5,
                "right" | "bottom" => size,
                _ => size * 0.5,
            },
            _ => {
                // Keywords can also appear as `left`/`top` on the
                // other axis; lengths/% resolve against the axis size.
                let _ = horiz;
                resolve_length(v, font_size, 16.0, viewport, Some(size)).unwrap_or(size * 0.5)
            }
        }
    };
    match style.get(PropertyId::TransformOrigin) {
        Some(CssValue::List(items)) => {
            let x = items.first().map(|v| resolve_axis(v, border_box.width, true));
            let y = items.get(1).map(|v| resolve_axis(v, border_box.height, false));
            (
                x.unwrap_or(border_box.width * 0.5),
                y.unwrap_or(border_box.height * 0.5),
            )
        }
        Some(v) => (
            resolve_axis(v, border_box.width, true),
            border_box.height * 0.5,
        ),
        None => (border_box.width * 0.5, border_box.height * 0.5),
    }
}

fn is_stacking_context(node: &LayoutNode) -> bool {
    if node.position == Position::Fixed {
        return true;
    }
    if node.position != Position::Static && node.z_index.is_some() {
        return true;
    }
    let opacity = style_number(&node.style, "opacity").unwrap_or(1.0);
    if opacity < 1.0 {
        return true;
    }
    !matches!(
        node.style.get(PropertyId::Transform),
        None | Some(CssValue::Keyword(_))
    )
}

fn is_visible(style: &ComputedStyle) -> bool {
    !matches!(style_keyword(style, "visibility"), Some("hidden"))
}

// ---------------------------------------------------------------------
// Display-list construction
// ---------------------------------------------------------------------

/// Build a display list from a layout tree, shaping text with the
/// fallback shaper (glyph id = code point, advance = 0.5em).
/// No images are available, so `<img>` and `background-image` emit
/// the M4 `#30363D` placeholder.
pub fn build_display_list(tree: &LayoutTree, _measurer: &dyn TextMeasurer) -> DisplayList {
    let shaper = FallbackShaper;
    build_display_list_with_shaper(tree, &shaper)
}

/// Build a display list from a layout tree, shaping text with `shaper`.
/// No images are available, so `<img>` and `background-image` emit
/// the M4 `#30363D` placeholder.
pub fn build_display_list_with_shaper(
    tree: &LayoutTree,
    shaper: &dyn TextShaper,
) -> DisplayList {
    build_display_list_with_shaper_and_images(
        tree,
        shaper,
        &HashMap::new(),
        None,
        &HashMap::new(),
        1.0,
    )
}

/// Build a display list from a layout tree, shaping text with `shaper`
/// and painting decoded images from `images` (absolute URL → image).
/// URLs are resolved against `base_url` (the document URL); an
/// `<img>` or `background-image` with no decoded image in the map
/// keeps the M4 `#30363D` placeholder. `canvas_bitmaps` is the
/// per-tab canvas snapshot (DOM-node pointer → bitmap, M85): a
/// `<canvas>` with an entry paints its bitmap scaled to the layout
/// box; a canvas WITHOUT an entry paints nothing (an undrawn canvas
/// is transparent — never a placeholder).
pub fn build_display_list_with_shaper_and_images(
    tree: &LayoutTree,
    shaper: &dyn TextShaper,
    images: &HashMap<String, Rc<DecodedImage>>,
    base_url: Option<&str>,
    canvas_bitmaps: &HashMap<usize, Rc<DecodedImage>>,
    device_pixel_ratio: f32,
) -> DisplayList {
    let mut list = DisplayList::new(tree.viewport);
    let Some(root) = &tree.root else {
        return list;
    };

    // 1. Canvas background: the html element's background paints the
    //    whole viewport; if html has none, the body's does (CSS 2.1
    //    §14.2). Otherwise the canvas defaults to white so raster
    //    output has a defined colour.
    let root_bg = style_color(&root.style, "background-color");
    let body = root
        .children
        .iter()
        .find(|c| c.node.as_ref().is_some_and(|n| n.borrow().tag_name() == Some("body")));
    let body_bg = body.and_then(|b| style_color(&b.style, "background-color"));
    let (canvas_color, canvas_source) = match (root_bg, body_bg) {
        (Some(c), _) if !c.is_transparent() => (c, root.node.clone()),
        (_, Some(c)) if !c.is_transparent() => (c, body.and_then(|b| b.node.clone())),
        _ => (PaintColor::WHITE, None),
    };
    list.items.push(DisplayItem::Background {
        rect: LayoutRect::new(0.0, 0.0, tree.viewport.width, tree.viewport.height),
        color: canvas_color,
        radii: CornerRadii::ZERO,
    });

    let mut ctx = BuilderCtx {
        list: &mut list,
        shaper,
        skip_bg: canvas_source,
        images,
        canvas_bitmaps,
        base_url: base_url.and_then(|u| veyra_core::parse_url(u).ok()),
        viewport_width: tree.viewport.width,
        viewport_height: tree.viewport.height,
        device_pixel_ratio,
        top_layer_current: None,
    };
    ctx.paint_box(root);
    // M222/M262 top layer: modal dialogs and open popovers
    // paint above everything in shared top-seq order, each
    // preceded by its ::backdrop over the viewport (dialog
    // default dim; popover default transparent per UA sheet).
    let mut modals: Vec<&LayoutNode> = Vec::new();
    collect_top_layer(root, &mut modals);
    modals.sort_by_key(|n| n.node.as_ref().map(|d| {
        let b = d.borrow();
        b.dialog_top_seq.max(b.popover_top_seq).max(b.fullscreen_top_seq)
    }).unwrap_or(0));
    for modal in modals {
        let is_dialog = modal.node.as_ref().is_some_and(|d| { let b=d.borrow(); b.dialog_modal || b.fullscreen });
        let backdrop = modal.style.custom_properties.get("--veyra-backdrop")
            .and_then(|v| match v { CssValue::Color(c) => Some(PaintColor::from_css(c)), _ => None })
            .unwrap_or(if is_dialog { PaintColor::new(0, 0, 0, 26) } else { PaintColor::new(0, 0, 0, 0) });
        if !backdrop.is_transparent() {
            ctx.list.items.push(DisplayItem::Background {
                rect: LayoutRect::new(0.0, 0.0, tree.viewport.width, tree.viewport.height),
                color: backdrop,
                radii: CornerRadii::ZERO,
            });
        }
        ctx.top_layer_current = modal.node.as_ref().map(|d| Rc::as_ptr(d) as *const () as usize);
        ctx.paint_box(modal);
        ctx.top_layer_current = None;
    }
    ctx.list.clone()
}

/// Like `build_display_list`, but with decoded images available.
pub fn build_display_list_with_images(
    tree: &LayoutTree,
    _measurer: &dyn TextMeasurer,
    images: &HashMap<String, Rc<DecodedImage>>,
    base_url: Option<&str>,
    canvas_bitmaps: &HashMap<usize, Rc<DecodedImage>>,
) -> DisplayList {
    let shaper = FallbackShaper;
    build_display_list_with_shaper_and_images(tree, &shaper, images, base_url, canvas_bitmaps, 1.0)
}

fn collect_top_layer<'a>(node: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
    if node.node.as_ref().is_some_and(|d| {
        let b = d.borrow();
        b.dialog_modal || b.popover_open || b.fullscreen
    }) {
        out.push(node);
    }
    for child in &node.children {
        collect_top_layer(child, out);
    }
}

struct BuilderCtx<'a> {
    list: &'a mut DisplayList,
    shaper: &'a dyn TextShaper,
    /// DOM node whose own background is already the canvas
    /// background (html or body) — skip it to avoid double paint.
    skip_bg: Option<NodeRef>,
    /// Decoded images by absolute URL (M8); empty in the plain
    /// builders, so `<img>` / `background-image` keep the M4
    /// placeholder there.
    images: &'a HashMap<String, Rc<DecodedImage>>,
    /// Canvas bitmaps by DOM-node pointer (M85); empty in the
    /// plain builders, so a `<canvas>` paints nothing there.
    /// Same key expression as the engine's intrinsic-size map
    /// (`Rc::as_ptr(node) as usize`).
    canvas_bitmaps: &'a HashMap<usize, Rc<DecodedImage>>,
    /// Document URL, for resolving relative image URLs.
    base_url: Option<VeyraUrl>,
    /// M213: for srcset candidate choice at paint time (must
    /// match the loader's choice or the image map misses).
    viewport_width: f32,
    viewport_height: f32,
    device_pixel_ratio: f32,
    /// M222: modal dialog currently painting in the top layer
    /// (its DOM pointer); other modal dialogs are skipped in
    /// normal flow and painted after the root, in top-seq order.
    top_layer_current: Option<usize>,
}

impl<'a> BuilderCtx<'a> {
    /// Resolve `raw` (a `src`/`url()` value) against the document
    /// URL and look the decoded image up in the image map.
    fn lookup_image(&self, raw: &str) -> Option<Rc<DecodedImage>> {
        let url = match &self.base_url {
            Some(base) => base.resolve(raw).ok()?,
            None => veyra_core::parse_url(raw).ok()?,
        };
        self.images.get(&url.to_display()).cloned()
    }
}

impl<'a> BuilderCtx<'a> {
    fn paint_box(&mut self, node: &LayoutNode) {
        // M222/M262: a modal dialog / open popover paints only
        // in the top layer pass.
        if let Some(dom) = &node.node {
            let top = { let b = dom.borrow(); b.dialog_modal || b.popover_open || b.fullscreen };
            if top {
                let ptr = Rc::as_ptr(dom) as *const () as usize;
                if self.top_layer_current != Some(ptr) {
                    return;
                }
            }
        }
        // M209 A200-M29: visibility:hidden suppresses this box's
        // own painting and its text, but a descendant that
        // re-specifies visibility:visible still paints (the
        // property inherits, so unspecified descendants stay
        // hidden via their own computed value).
        let visible = is_visible(&node.style);
        // Text-run leaves are painted via their parent's line
        // fragments, never on their own (their style is a clone of
        // the parent's — painting it would duplicate backgrounds).
        if node.text.is_some() {
            return;
        }
        let bb = node.box_model.border_box();
        let font_size = font_size_of(&node.style);
        let is_inline = node.display == Display::Inline;

        // Stacking-context wrappers (transform outermost, then
        // opacity) wrap the node's whole subtree.
        let mut pushed_transform = false;
        let mut pushed_opacity = false;
        if is_stacking_context(node) {
            if let Some(v) = node.style.get(PropertyId::Transform) {
                let m = Transform::parse(v, font_size, bb);
                if !m.is_identity() {
                    let (ox, oy) = resolve_origin(&node.style, bb);
                    let m = m.with_origin(bb.x + ox, bb.y + oy);
                    self.list.items.push(DisplayItem::PushTransform { transform: m });
                    pushed_transform = true;
                }
            }
            if let Some(opacity) = style_number(&node.style, "opacity") {
                if opacity < 1.0 {
                    self.list.items.push(DisplayItem::PushOpacity {
                        opacity: opacity.clamp(0.0, 1.0),
                    });
                    pushed_opacity = true;
                }
            }
        }

        // Own box painting. Inline boxes paint backgrounds/borders
        // per fragment (below); anonymous boxes carry a clone of
        // their container's style and must not duplicate it.
        let paint_own = visible && !is_inline && !node.is_anonymous;
        if paint_own {
            let radii = resolve_radii(&node.style, bb);
            let is_canvas_source = node
                .node
                .as_ref()
                .zip(self.skip_bg.as_ref())
                .is_some_and(|(a, b)| Rc::ptr_eq(a, b));
            // Outer box shadow first (before the background).
            let text_color = style_color(&node.style, "color").unwrap_or(PaintColor::BLACK);
            if let Some(v) = node.style.get(PropertyId::BoxShadow) {
                if let Some(sh) = parse_shadow(v, font_size, bb, true, text_color) {
                    // Inset shadows are recorded in the list but the
                    // M4 rasterizer skips them (documented).
                    self.list.items.push(DisplayItem::BoxShadow {
                        rect: bb,
                        shadow: sh,
                        radii,
                    });
                }
            }
            // Background colour (transparent -> no item).
            if !is_canvas_source {
                if let Some(c) = style_color(&node.style, "background-color") {
                    if !c.is_transparent() {
                        self.list.items.push(DisplayItem::Background {
                            rect: bb,
                            color: c,
                            radii,
                        });
                    }
                }
            }
            // background-image: url(...) — a decoded image tiles
            // at natural size from the box's top-left (M8; no
            // background-size/position support yet); without a
            // decoded image the M4 placeholder stays.
            if let Some(CssValue::Url(url)) = node.style.get_str("background-image") {
                match self.lookup_image(url) {
                    Some(image) => self.list.items.push(DisplayItem::Image {
                        rect: bb,
                        image,
                        repeat: true,
                    }),
                    None => self.list.items.push(DisplayItem::ImagePlaceholder {
                        rect: bb,
                        label: url.clone(),
                    }),
                }
            }
            // Border (one width/style/colour for all sides, M2).
            let bw = border_width(&node.style, font_size, 16.0);
            let bstyle = style_keyword(&node.style, "border-style")
                .map(BorderStyle::from_keyword)
                .unwrap_or(BorderStyle::None);
            if bw > 0.0 && bstyle.paints() {
                let bcolor = style_color(&node.style, "border-color")
                    .unwrap_or(PaintColor::BLACK);
                self.list.items.push(DisplayItem::Border {
                    rect: bb,
                    width: bw,
                    style: bstyle,
                    color: bcolor,
                    radii,
                });
            }
            // <img> / <input type=image>: a decoded image is
            // scaled to the layout box (M8/M56); without one the
            // M4 placeholder stays.
            if node
                .node
                .as_ref()
                .is_some_and(|n| n.borrow().is_image_element())
            {
                let vp = veyra_css::Viewport::new(self.viewport_width, self.viewport_height);
                let src = node.node.as_ref().and_then(|n| {
                    veyra_core::img_element_source_url(n, self.viewport_width, self.device_pixel_ratio, &|m| veyra_css::media_query_applies(m, &vp))
                });
                let decoded = src.as_deref().and_then(|s| self.lookup_image(s));
                match decoded {
                    Some(image) => self.list.items.push(DisplayItem::Image {
                        rect: bb,
                        image,
                        repeat: false,
                    }),
                    None => {
                        let label = node
                            .node
                            .as_ref()
                            .and_then(|n| {
                                let n = n.borrow();
                                n.get_attribute("alt")
                                    .map(|s| s.to_string())
                                    .or_else(|| n.get_attribute("src").map(|s| s.to_string()))
                            })
                            .unwrap_or_default();
                        self.list.items.push(DisplayItem::ImagePlaceholder {
                            rect: bb,
                            label,
                        });
                    }
                }
            }
            // <canvas>: a bitmap snapshot in the canvas map paints
            // scaled to the layout box (M85 — the existing `Image`
            // item, no new raster path). No entry → nothing: an
            // undrawn canvas is transparent, never a placeholder.
            if node
                .node
                .as_ref()
                .is_some_and(|n| n.borrow().is_canvas_element())
            {
                let key = node
                    .node
                    .as_ref()
                    .map(|n| Rc::as_ptr(n) as *const () as usize);
                if let Some(key) = key {
                    if let Some(image) = self.canvas_bitmaps.get(&key) {
                        self.list.items.push(DisplayItem::Image {
                            rect: bb,
                            image: image.clone(),
                            repeat: false,
                        });
                    }
                }
            }
        }

        // Clip: overflow hidden/scroll/auto clips the node's lines
        // and descendants (not its own background/border, which are
        // already emitted above).
        let pushed_clip = node.clip.is_some();
        if let Some(clip) = node.clip {
            self.list.items.push(DisplayItem::PushClip { rect: clip });
        }

        // M209 A200-M29: descendant paint order. Positioned /
        // stacking-context descendants participate in THIS
        // stacking context (nearest SC ancestor), not in their
        // DOM parent: collect them through static, non-SC,
        // non-clip inflow ancestors and paint negative-z before
        // inflow, auto/0 and positive-z after inflow. A clip
        // ancestor stops the hoist (its subtree paints as a
        // unit inside the clip, as before).
        let mut groups = PaintGroups::default();
        for child in &node.children {
            collect_paint_groups(child, &mut groups);
        }
        groups.negative.sort_by_key(|c| c.z_index.unwrap_or(0));
        groups.positive.sort_by_key(|c| c.z_index.unwrap_or(0));
        for child in &groups.negative {
            self.paint_box(child);
        }
        self.paint_lines(node);
        for child in &node.children {
            self.paint_inflow(child, &groups.collected);
        }
        for child in &groups.auto {
            self.paint_box(child);
        }
        for child in &groups.positive {
            self.paint_box(child);
        }

        if pushed_clip {
            self.list.items.push(DisplayItem::PopClip);
        }
        if pushed_opacity {
            self.list.items.push(DisplayItem::PopOpacity);
        }
        if pushed_transform {
            self.list.items.push(DisplayItem::PopTransform);
        }
    }

    /// Paint a node's line fragments: inline backgrounds/borders
    /// (innermost element only) then text runs.
    fn paint_lines(&mut self, node: &LayoutNode) {
        for line in &node.lines {
            for frag in &line.fragments {
                // M209: a hidden fragment paints nothing; a
                // visible fragment inside a hidden container
                // still paints (checked per fragment below via
                // frag_style, so resolve style first).
                // Style of the innermost element the fragment
                // belongs to; anonymous text uses the container's.
                let frag_style: &ComputedStyle = match &frag.node {
                    Some(n) => node
                        .find_by_node(n)
                        .map(|ln| &*ln.style)
                        .unwrap_or(&node.style),
                    None => &node.style,
                };
                // Inline backgrounds/borders for real child
                // elements only: the container's own background is
                // painted by paint_box above, and a fragment whose
                // element IS the container must not repaint it.
                if !is_visible(frag_style) {
                    continue;
                }
                let is_own_fragment = match (&frag.node, &node.node) {
                    (Some(f), Some(n)) => Rc::ptr_eq(f, n),
                    _ => false,
                };
                if frag.node.is_some() && !is_own_fragment {
                    if let Some(c) = style_color(frag_style, "background-color") {
                        if !c.is_transparent() {
                            self.list.items.push(DisplayItem::Background {
                                rect: frag.rect,
                                color: c,
                                radii: CornerRadii::ZERO,
                            });
                        }
                    }
                    let fsize = font_size_of(frag_style);
                    let bw = border_width(frag_style, fsize, 16.0);
                    let bstyle = style_keyword(frag_style, "border-style")
                        .map(BorderStyle::from_keyword)
                        .unwrap_or(BorderStyle::None);
                    if bw > 0.0 && bstyle.paints() {
                        let bcolor = style_color(frag_style, "border-color")
                            .unwrap_or(PaintColor::BLACK);
                        self.list.items.push(DisplayItem::Border {
                            rect: frag.rect,
                            width: bw,
                            style: bstyle,
                            color: bcolor,
                            radii: CornerRadii::ZERO,
                        });
                    }
                }
                if frag.text().is_empty() {
                    continue;
                }
                let fsize = font_size_of(frag_style);
                let family = font_family(frag_style);
                let weight = resolve_font_weight(frag_style, 400);
                let color = style_color(frag_style, "color").unwrap_or(PaintColor::BLACK);
                let glyphs = self.shaper.shape_text(frag.text(), fsize, &family, weight);
                if glyphs.is_empty() {
                    continue;
                }
                // Lay glyphs out from the fragment's left edge at
                // its baseline (layout already placed the fragment).
                let mut run_glyphs: Vec<ShapedGlyph> = Vec::with_capacity(glyphs.len());
                let mut x = frag.rect.x;
                for g in glyphs {
                    run_glyphs.push(ShapedGlyph {
                        glyph_id: g.glyph_id,
                        x,
                        y: frag.baseline,
                        advance: g.advance,
                    });
                    x += g.advance;
                }
                // text-shadow: first shadow only, as a separate
                // offset Text item before the main run. The font
                // path is resolved once per fragment: it identifies
                // the exact font file the shaper used, so indexed
                // glyphs keep their meaning at raster time.
                let font_path = self.shaper.font_path(&family, weight);
                if let Some(v) = frag_style.get(PropertyId::TextShadow) {
                    if let Some(sh) = parse_shadow(v, fsize, frag.rect, false, color) {
                        let shadow_glyphs: Vec<ShapedGlyph> = run_glyphs
                            .iter()
                            .map(|g| ShapedGlyph {
                                x: g.x + sh.offset_x,
                                y: g.y + sh.offset_y,
                                ..*g
                            })
                            .collect();
                        self.list.items.push(DisplayItem::Text {
                            run: TextRun {
                                glyphs: shadow_glyphs,
                                font_size: fsize,
                                font_family: family.to_string(),
                                font_weight: weight,
                                color: sh.color,
                                baseline: frag.baseline + sh.offset_y,
                                font_path: font_path.clone(),
                            },
                            shadow: None,
                        });
                    }
                }
                self.list.items.push(DisplayItem::Text {
                    run: TextRun {
                        glyphs: run_glyphs,
                        font_size: fsize,
                        font_family: family.to_string(),
                        font_weight: weight,
                        color,
                        baseline: frag.baseline,
                        font_path,
                    },
                    shadow: None,
                });
            }
        }
    }

    /// Paint an inflow child (and its inflow descendants),
    /// skipping nodes collected into the stacking-context
    /// groups. Clip subtrees paint as a unit via `paint_box`.
    fn paint_inflow(&mut self, node: &LayoutNode, collected: &std::collections::HashSet<usize>) {
        if collected.contains(&(node as *const LayoutNode as usize)) {
            return;
        }
        if node.clip.is_some() {
            self.paint_box(node);
            return;
        }
        // Reuse paint_box's own-box logic by painting this node
        // as a pseudo stacking context only when it has grouped
        // descendants of its own; otherwise the simple path:
        // own box + lines + inflow children. paint_box already
        // implements exactly that plus group collection, and
        // the groups it collects here are the same nodes the
        // ancestor collected — so guard against double paint
        // by only recursing inflow here.
        self.paint_box_inflow_only(node, collected);
    }

    fn paint_box_inflow_only(&mut self, node: &LayoutNode, collected: &std::collections::HashSet<usize>) {
        if node.text.is_some() {
            return;
        }
        let visible = is_visible(&node.style);
        let bb = node.box_model.border_box();
        let font_size = font_size_of(&node.style);
        let is_inline = node.display == Display::Inline;
        if visible && !is_inline && !node.is_anonymous {
            let radii = resolve_radii(&node.style, bb);
            let is_canvas_source = node
                .node
                .as_ref()
                .zip(self.skip_bg.as_ref())
                .is_some_and(|(a, b)| Rc::ptr_eq(a, b));
            let text_color = style_color(&node.style, "color").unwrap_or(PaintColor::BLACK);
            if let Some(v) = node.style.get(PropertyId::BoxShadow) {
                if let Some(sh) = parse_shadow(v, font_size, bb, true, text_color) {
                    self.list.items.push(DisplayItem::BoxShadow { rect: bb, shadow: sh, radii });
                }
            }
            if !is_canvas_source {
                if let Some(c) = style_color(&node.style, "background-color") {
                    if !c.is_transparent() {
                        self.list.items.push(DisplayItem::Background { rect: bb, color: c, radii });
                    }
                }
            }
            if let Some(CssValue::Url(url)) = node.style.get_str("background-image") {
                match self.lookup_image(url) {
                    Some(image) => self.list.items.push(DisplayItem::Image { rect: bb, image, repeat: true }),
                    None => self.list.items.push(DisplayItem::ImagePlaceholder { rect: bb, label: url.clone() }),
                }
            }
            let bw = border_width(&node.style, font_size, 16.0);
            let bstyle = style_keyword(&node.style, "border-style")
                .map(BorderStyle::from_keyword)
                .unwrap_or(BorderStyle::None);
            if bw > 0.0 && bstyle.paints() {
                let bcolor = style_color(&node.style, "border-color").unwrap_or(PaintColor::BLACK);
                self.list.items.push(DisplayItem::Border { rect: bb, width: bw, style: bstyle, color: bcolor, radii });
            }
            if node.node.as_ref().is_some_and(|n| n.borrow().is_image_element()) {
                let vp = veyra_css::Viewport::new(self.viewport_width, self.viewport_height);
                let src = node.node.as_ref().and_then(|n| {
                    veyra_core::img_element_source_url(n, self.viewport_width, self.device_pixel_ratio, &|m| veyra_css::media_query_applies(m, &vp))
                });
                let decoded = src.as_deref().and_then(|s| self.lookup_image(s));
                match decoded {
                    Some(image) => self.list.items.push(DisplayItem::Image { rect: bb, image, repeat: false }),
                    None => {
                        let label = node.node.as_ref().and_then(|n| {
                            let n = n.borrow();
                            n.get_attribute("alt").map(|s| s.to_string()).or_else(|| n.get_attribute("src").map(|s| s.to_string()))
                        }).unwrap_or_default();
                        self.list.items.push(DisplayItem::ImagePlaceholder { rect: bb, label });
                    }
                }
            }
            if node.node.as_ref().is_some_and(|n| n.borrow().is_canvas_element()) {
                let key = node.node.as_ref().map(|n| Rc::as_ptr(n) as *const () as usize);
                if let Some(key) = key {
                    if let Some(image) = self.canvas_bitmaps.get(&key) {
                        self.list.items.push(DisplayItem::Image { rect: bb, image: image.clone(), repeat: false });
                    }
                }
            }
        }
        self.paint_lines(node);
        for child in &node.children {
            self.paint_inflow(child, collected);
        }
    }
}

/// M209 A200-M29: stacking-context paint groups collected from
/// descendants (see `paint_box`).
#[derive(Default)]
struct PaintGroups<'a> {
    negative: Vec<&'a LayoutNode>,
    auto: Vec<&'a LayoutNode>,
    positive: Vec<&'a LayoutNode>,
    collected: std::collections::HashSet<usize>,
}

fn collect_paint_groups<'a>(node: &'a LayoutNode, groups: &mut PaintGroups<'a>) {
    if node.text.is_some() {
        return;
    }
    if is_stacking_context(node) {
        groups.collected.insert(node as *const LayoutNode as usize);
        match node.z_index {
            Some(z) if z < 0 => groups.negative.push(node),
            Some(z) if z > 0 => groups.positive.push(node),
            _ => groups.auto.push(node),
        }
        return;
    }
    if node.position != Position::Static {
        groups.collected.insert(node as *const LayoutNode as usize);
        groups.auto.push(node);
        return;
    }
    if node.clip.is_some() {
        return; // paints as a unit in inflow, inside its clip
    }
    for child in &node.children {
        collect_paint_groups(child, groups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bg(x: f32, y: f32, w: f32, h: f32) -> DisplayItem {
        DisplayItem::Background {
            rect: LayoutRect::new(x, y, w, h),
            color: PaintColor::new(255, 0, 0, 255),
            radii: CornerRadii::ZERO,
        }
    }

    #[test]
    fn translated_shifts_rects_glyphs_and_baseline() {
        let run = TextRun {
            glyphs: vec![
                ShapedGlyph { glyph_id: GlyphId::CodePoint('H'), x: 10.0, y: 20.0, advance: 8.0 },
                ShapedGlyph { glyph_id: GlyphId::CodePoint('i'), x: 18.0, y: 20.0, advance: 4.0 },
            ],
            font_size: 16.0,
            font_family: "sans-serif".to_string(),
            font_weight: 400,
            color: PaintColor::BLACK,
            baseline: 20.0,
            font_path: None,
        };
        let text = DisplayItem::Text { run, shadow: None };
        let moved = text.translated(-10.0, -20.0);
        match &moved {
            DisplayItem::Text { run, .. } => {
                assert_eq!(run.glyphs[0].x, 0.0);
                assert_eq!(run.glyphs[0].y, 0.0);
                assert_eq!(run.glyphs[1].x, 8.0);
                assert_eq!(run.baseline, 0.0);
            }
            _ => panic!("expected Text"),
        }
        // Rects move; transform matrices do not.
        assert_eq!(bg(10.0, 20.0, 30.0, 40.0).translated(5.0, -5.0).paint_rect(),
                   Some(LayoutRect::new(15.0, 15.0, 30.0, 40.0)));
        let t = Transform::translate(3.0, 4.0);
        match (DisplayItem::PushTransform { transform: t }).translated(100.0, 100.0) {
            DisplayItem::PushTransform { transform } => assert_eq!(transform, t),
            _ => panic!("expected PushTransform"),
        }
        // List translation shifts items and replaces the size.
        let list = DisplayList {
            items: vec![bg(10.0, 20.0, 30.0, 40.0)],
            size: LayoutSize::new(800.0, 600.0),
        };
        let moved = list.translated(-10.0, -20.0, LayoutSize::new(30.0, 40.0));
        assert_eq!(moved.size, LayoutSize::new(30.0, 40.0));
        assert_eq!(moved.items[0].paint_rect(), Some(LayoutRect::new(0.0, 0.0, 30.0, 40.0)));
    }

    #[test]
    fn paint_rect_covers_text_and_shadow() {
        let run = TextRun {
            glyphs: vec![
                ShapedGlyph { glyph_id: GlyphId::CodePoint('H'), x: 10.0, y: 20.0, advance: 8.0 },
                ShapedGlyph { glyph_id: GlyphId::CodePoint('i'), x: 18.0, y: 20.0, advance: 4.0 },
            ],
            font_size: 16.0,
            font_family: "sans-serif".to_string(),
            font_weight: 400,
            color: PaintColor::BLACK,
            baseline: 20.0,
            font_path: None,
        };
        let text = DisplayItem::Text { run, shadow: None };
        assert_eq!(text.paint_rect(), Some(LayoutRect::new(10.0, 4.0, 12.0, 16.0)));
        let shadow = DisplayItem::BoxShadow {
            rect: LayoutRect::new(10.0, 10.0, 20.0, 20.0),
            shadow: Shadow::outer(5.0, -3.0, 0.0, 2.0, PaintColor::BLACK),
            radii: CornerRadii::ZERO,
        };
        assert_eq!(
            shadow.paint_rect(),
            Some(LayoutRect::new(8.0, 5.0, 29.0, 27.0))
        );
        assert_eq!(DisplayItem::PopClip.paint_rect(), None);
        assert_eq!(DisplayItem::PushOpacity { opacity: 0.5 }.paint_rect(), None);
    }

    /// Build a layout tree for `html` at 800x600 (M8 image tests).
    fn tree_for(html: &str) -> LayoutTree {
        let doc = veyra_html::parse_document(html).document;
        let mut engine = veyra_style::StyleEngine::new();
        let styles = engine.compute(&doc);
        veyra_layout::layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &veyra_layout::FixedMeasurer(0.5),
        )
    }

    fn bg_colors(list: &DisplayList) -> Vec<(u8, u8, u8)> {
        list.items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Background { color, .. } => Some((color.r, color.g, color.b)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn m209_visibility_visible_child_paints_inside_hidden_parent() {
        let tree = tree_for(
            "<body style=\"margin:0\"><div style=\"visibility:hidden;background:#ff0000;width:100px;height:100px\">\
             <div style=\"visibility:visible;background:#00ff00;width:50px;height:50px\"></div></div></body>",
        );
        let list = build_display_list(&tree, &veyra_layout::FixedMeasurer(0.5));
        let colors = bg_colors(&list);
        assert!(colors.contains(&(0, 255, 0)), "visible child paints: {colors:?}");
        assert!(!colors.contains(&(255, 0, 0)), "hidden parent does not: {colors:?}");
    }

    #[test]
    fn m209_positioned_descendant_paints_after_later_inflow_sibling() {
        // Absolute descendant of the first inflow box must paint
        // after the second inflow sibling's background.
        let tree = tree_for(
            "<body style=\"margin:0\">\
             <div style=\"background:#ff0000;width:100px;height:100px\">\
               <div style=\"position:absolute;left:0;top:0;background:#0000ff;width:50px;height:50px\"></div></div>\
             <div style=\"background:#00ff00;width:100px;height:100px;margin-top:-100px\"></div></body>",
        );
        let list = build_display_list(&tree, &veyra_layout::FixedMeasurer(0.5));
        let colors = bg_colors(&list);
        let green = colors.iter().position(|c| *c == (0, 255, 0)).unwrap();
        let blue = colors.iter().position(|c| *c == (0, 0, 255)).unwrap();
        assert!(blue > green, "positioned descendant last: {colors:?}");
    }

    #[test]
    fn m209_negative_z_descendant_paints_before_inflow() {
        let tree = tree_for(
            "<body style=\"margin:0\">\
             <div style=\"background:#ff0000;width:100px;height:100px\">\
               <div style=\"position:absolute;z-index:-1;left:0;top:0;background:#0000ff;width:50px;height:50px\"></div></div></body>",
        );
        let list = build_display_list(&tree, &veyra_layout::FixedMeasurer(0.5));
        let colors = bg_colors(&list);
        let red = colors.iter().position(|c| *c == (255, 0, 0)).unwrap();
        let blue = colors.iter().position(|c| *c == (0, 0, 255)).unwrap();
        assert!(blue < red, "negative z before inflow bg: {colors:?}");
    }

    /// A 2x2 solid-red decoded image.
    fn red_image() -> Rc<DecodedImage> {
        Rc::new(DecodedImage {
            width: 2,
            height: 2,
            rgba: vec![255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255],
        })
    }

    #[test]
    fn img_with_decoded_image_emits_image_item() {
        let tree = tree_for(
            "<body style=\"margin:0\"><img src=\"x.png\" style=\"display:block;width:20px;height:10px\"></body>",
        );
        let mut images = HashMap::new();
        images.insert("http://example.com/x.png".to_string(), red_image());
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &images,
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 1);
        assert_eq!(list.count_kind("ImagePlaceholder"), 0);
        let item = list
            .items
            .iter()
            .find(|i| matches!(i, DisplayItem::Image { .. }))
            .expect("Image item");
        match item {
            DisplayItem::Image { rect, image, repeat } => {
                assert_eq!(*rect, LayoutRect::new(0.0, 0.0, 20.0, 10.0));
                assert_eq!(image.width, 2);
                assert!(!repeat, "<img> is scaled, not tiled");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn background_image_with_decoded_image_tiles() {
        let tree = tree_for(
            "<body style=\"margin:0\"><div style=\"width:30px;height:20px;background-image:url(bg.png)\"></div></body>",
        );
        let mut images = HashMap::new();
        images.insert("http://example.com/bg.png".to_string(), red_image());
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &images,
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 1);
        let item = list
            .items
            .iter()
            .find(|i| matches!(i, DisplayItem::Image { .. }))
            .expect("Image item");
        match item {
            DisplayItem::Image { rect, repeat, .. } => {
                assert_eq!(*rect, LayoutRect::new(0.0, 0.0, 30.0, 20.0));
                assert!(repeat, "background-image tiles at natural size");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn img_without_decoded_image_keeps_placeholder() {
        let tree = tree_for(
            "<body style=\"margin:0\"><img src=\"missing.png\" style=\"width:20px;height:10px\"></body>",
        );
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &HashMap::new(),
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 0);
        assert_eq!(list.count_kind("ImagePlaceholder"), 1);
    }

    #[test]
    fn image_input_with_decoded_image_emits_image_item() {
        // M56: an <input type=image> paints its decoded image at
        // its box, exactly like an <img> (analogue of
        // `img_with_decoded_image_emits_image_item`).
        let tree = tree_for(
            "<body style=\"margin:0\"><input type=\"image\" src=\"x.png\" style=\"display:block;width:20px;height:10px\"></body>",
        );
        let mut images = HashMap::new();
        images.insert("http://example.com/x.png".to_string(), red_image());
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &images,
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 1);
        assert_eq!(list.count_kind("ImagePlaceholder"), 0);
        let item = list
            .items
            .iter()
            .find(|i| matches!(i, DisplayItem::Image { .. }))
            .expect("Image item");
        match item {
            DisplayItem::Image { rect, image, repeat } => {
                assert_eq!(*rect, LayoutRect::new(0.0, 0.0, 20.0, 10.0));
                assert_eq!(image.width, 2);
                assert!(!repeat, "<input type=image> is scaled, not tiled");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn image_input_without_decoded_image_keeps_placeholder() {
        // M56: a broken-src input keeps the placeholder, like a
        // broken img (no invented broken-image icon).
        let tree = tree_for(
            "<body style=\"margin:0\"><input type=\"image\" src=\"missing.png\" style=\"width:20px;height:10px\"></body>",
        );
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &HashMap::new(),
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 0);
        assert_eq!(list.count_kind("ImagePlaceholder"), 1);
    }

    /// Walk the layout tree for the `<canvas>` DOM node's pointer
    /// (the same key the engine's canvas map uses).
    fn canvas_node_key(node: &LayoutNode) -> Option<usize> {
        if node
            .node
            .as_ref()
            .is_some_and(|n| n.borrow().is_canvas_element())
        {
            return node.node.as_ref().map(|n| Rc::as_ptr(n) as *const () as usize);
        }
        node.children.iter().find_map(canvas_node_key)
    }

    #[test]
    fn canvas_with_bitmap_emits_image_item() {
        // M85: a canvas with a snapshot in the map paints its
        // bitmap as an `Image` item scaled to the layout box,
        // never tiled, never a placeholder.
        let tree = tree_for(
            "<body style=\"margin:0\"><canvas width=\"20\" height=\"10\" style=\"display:block;width:20px;height:10px\"></canvas></body>",
        );
        let key = canvas_node_key(tree.root.as_ref().unwrap()).expect("canvas node in tree");
        let mut canvases = HashMap::new();
        canvases.insert(key, red_image());
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &HashMap::new(),
            Some("http://example.com/page.html"),
            &canvases,
        );
        assert_eq!(list.count_kind("Image"), 1);
        assert_eq!(list.count_kind("ImagePlaceholder"), 0);
        let item = list
            .items
            .iter()
            .find(|i| matches!(i, DisplayItem::Image { .. }))
            .expect("Image item");
        match item {
            DisplayItem::Image { rect, image, repeat } => {
                assert_eq!(*rect, LayoutRect::new(0.0, 0.0, 20.0, 10.0));
                assert_eq!(image.width, 2);
                assert!(!repeat, "canvas bitmap is scaled, not tiled");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn canvas_without_bitmap_paints_nothing() {
        // M85: an undrawn canvas is transparent — no `Image`
        // item AND no placeholder (unlike a broken <img>).
        let tree = tree_for(
            "<body style=\"margin:0\"><canvas width=\"20\" height=\"10\" style=\"display:block;width:20px;height:10px\"></canvas></body>",
        );
        let list = build_display_list_with_images(
            &tree,
            &veyra_layout::FixedMeasurer(0.5),
            &HashMap::new(),
            Some("http://example.com/page.html"),
            &HashMap::new(),
        );
        assert_eq!(list.count_kind("Image"), 0);
        assert_eq!(list.count_kind("ImagePlaceholder"), 0);
    }
}
