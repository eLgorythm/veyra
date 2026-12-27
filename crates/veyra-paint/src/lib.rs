//! Paint engine for Veyra Core (Milestone 4): display lists and
//! software rasterization.
//!
//! The display list is a flat, ordered sequence of paint operations
//! built from the layout tree (see [`display`]); [`raster`] turns it
//! into pixels. Nothing here touches the DOM, style computation, or
//! layout — those are inputs.

pub mod canvas;
pub mod display;
pub mod paint;
pub mod raster;
pub mod text;

pub use display::{
    build_display_list, build_display_list_with_images, build_display_list_with_shaper,
    build_display_list_with_shaper_and_images, BorderStyle, CornerRadii, DisplayItem,
    DisplayList, GlyphId, PaintColor, Shadow, ShapedGlyph, TextRun, Transform,
};
pub use paint::PaintEngine;
pub use raster::{
    capped_pixmap_size, system_font_available, NullRasterizer, Pixmap, Rasterizer, MAX_PIXMAP_DIM, MAX_PIXMAP_PIXELS,
};
pub use text::{FallbackShaper, ShapedGlyphOut, TextShaper};

#[cfg(feature = "skia")]
pub use raster::{encode_png, TinySkiaRasterizer};

/// Canvas 2d drawing surface (M85, Tier 1) — skia only: without
/// the rasterizer there is no bitmap to draw into.
#[cfg(feature = "skia")]
pub use canvas::{
    CanvasFillRule, CanvasFont, CanvasLineCap, CanvasLineJoin, CanvasPaint, CanvasSurface,
    CompositeOp, FilterOp, GradientSpec, PathSeg, PatternRepeat, PatternSpec, TextAlign,
    TextBaseline, TextMetricsData,
    DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_IMAGE_DATA_PIXELS, MAX_PATH_SEGMENTS, MAX_PIXELS,
    MAX_SAVE_DEPTH,
};

#[cfg(feature = "real-text")]
pub use text::ShapedTextShaper;
