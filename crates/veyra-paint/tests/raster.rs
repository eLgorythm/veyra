//! Raster pixel tests (M4). Skia tests are gated on the `skia`
//! feature and skip gracefully without it — they never fake a pass.
//! Pixels are checked against real renders; PNG output is verified
//! by decoding its IHDR chunk by hand (no extra test dependency).

use veyra_engine_api::{Config, Engine};
use veyra_layout::FixedMeasurer;
use veyra_paint::display::build_display_list;
use veyra_paint::{NullRasterizer, PaintColor, Pixmap, Rasterizer};

fn paint_list(html: &str) -> veyra_paint::DisplayList {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    let tree = engine.layout(800.0, 600.0);
    build_display_list(tree, &FixedMeasurer(0.5))
}

#[test]
fn null_rasterizer_counts_but_renders_nothing() {
    let list = paint_list(
        "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red\"></div></body>",
    );
    let mut r = NullRasterizer::default();
    let px = r.rasterize(&list);
    assert_eq!(r.rendered_items, list.items.len());
    assert!(px.is_blank(), "NullRasterizer never fakes pixels");
    assert_eq!((px.width, px.height), (800, 600));
    assert_eq!(px.pixel(0, 0), Some(PaintColor::new(0, 0, 0, 0)));
}

#[cfg(feature = "skia")]
mod skia_tests {
    use super::*;
    use veyra_paint::{encode_png, TinySkiaRasterizer};

    fn rasterize(html: &str) -> (Pixmap, TinySkiaRasterizer) {
        let list = paint_list(html);
        let mut r = TinySkiaRasterizer::new();
        let px = r.rasterize(&list);
        (px, r)
    }

    fn is_white(p: PaintColor) -> bool {
        p == PaintColor::WHITE
    }

    #[test]
    fn red_div_centre_red_corner_white() {
        let (px, r) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red\"></div></body>",
        );
        assert_eq!(r.missing_font_count, 0);
        assert_eq!(px.pixel(20, 20), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(px.pixel(100, 100), Some(PaintColor::WHITE));
        assert_eq!(px.pixel(39, 39), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(px.pixel(40, 40), Some(PaintColor::WHITE));
    }

    #[test]
    fn border_pixels() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:100px;height:50px;border:4px solid black\"></div></body>",
        );
        assert_eq!(px.pixel(2, 25), Some(PaintColor::BLACK), "left border");
        assert_eq!(px.pixel(50, 2), Some(PaintColor::BLACK), "top border");
        assert_eq!(px.pixel(50, 25), Some(PaintColor::WHITE), "inside: no background");
    }

    #[test]
    fn text_renders_non_blank_pixels() {
        let (px, r) = rasterize(
            "<body style=\"margin:0\"><div style=\"font-size:16px;color:black\">Hi</div></body>",
        );
        assert_eq!(r.missing_font_count, 0, "DejaVu Sans must resolve");
        let mut non_blank = 0;
        for y in 0..20 {
            for x in 0..30 {
                if let Some(p) = px.pixel(x, y) {
                    if !is_white(p) {
                        non_blank += 1;
                    }
                }
            }
        }
        assert!(non_blank >= 1, "expected >= 1 text pixel, got {non_blank}");
    }

    #[test]
    fn clip_hides_overflow_text() {
        // padding-top (not margin-top: margins collapse through the
        // parent and would move the text back inside the clip).
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:100px;height:20px;overflow:hidden\">\
             <div style=\"padding-top:30px;font-size:16px\">Hi</div></div></body>",
        );
        // The inner text sits below the 20px clip: nothing but
        // canvas white may show in that region.
        for y in 30..60 {
            for x in 0..100 {
                assert_eq!(px.pixel(x, y), Some(PaintColor::WHITE), "pixel ({x},{y}) leaked past clip");
            }
        }
    }

    #[test]
    fn opacity_blends_over_white() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red;opacity:0.5\"></div></body>",
        );
        let p = px.pixel(20, 20).unwrap();
        // (255,0,0) at 50% over white -> (255,127,127); allow +-1.
        assert_eq!(p.r, 255);
        assert!((p.g as i32 - 127).abs() <= 1, "green {} != ~127", p.g);
        assert!((p.b as i32 - 127).abs() <= 1, "blue {} != ~127", p.b);
        assert_eq!(p.a, 255);
    }

    #[test]
    fn rounded_corner_leaves_corner_canvas() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red;border-radius:20px\"></div></body>",
        );
        assert_eq!(px.pixel(20, 20), Some(PaintColor::new(255, 0, 0, 255)));
        assert_eq!(px.pixel(1, 1), Some(PaintColor::WHITE), "outside the rounded corner");
        assert_eq!(px.pixel(2, 20), Some(PaintColor::new(255, 0, 0, 255)));
    }

    #[test]
    fn box_shadow_solid_offset_rect() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;box-shadow:5px 5px 0 black\"></div></body>",
        );
        // Shadow rect (5,5)-(45,45), solid (no blur in tiny-skia).
        assert_eq!(px.pixel(44, 44), Some(PaintColor::BLACK));
        assert_eq!(px.pixel(2, 2), Some(PaintColor::WHITE), "no div background here");
    }

    #[test]
    fn png_signature_and_dimensions() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red\"></div></body>",
        );
        let bytes = encode_png(&px);
        assert!(bytes.len() > 8);
        assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10], "PNG signature");
        // IHDR: length(4) + "IHDR"(4) + width(4 BE) + height(4 BE).
        assert_eq!(&bytes[12..16], b"IHDR".as_slice(), "first chunk is IHDR");
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((w, h), (800, 600));
    }

    #[test]
    fn translate_moves_pixels() {
        let (px, _) = rasterize(
            "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red;transform:translate(100px, 0px)\"></div></body>",
        );
        assert_eq!(px.pixel(20, 20), Some(PaintColor::WHITE), "div moved away");
        assert_eq!(px.pixel(120, 20), Some(PaintColor::new(255, 0, 0, 255)));
    }
}

/// Real-shaped runs rasterized by glyph *index* (feature
/// `real-text`). These tests pin the fix for the M4 bug where
/// `TinySkiaRasterizer` interpreted font glyph indices as Unicode
/// code points: Arabic joining forms and Latin glyphs rendered
/// wrong glyphs or nothing. The old code path would leave the
/// Arabic run blank (indices land on control characters) and the
/// Latin run wrong.
#[cfg(all(feature = "skia", feature = "real-text"))]
mod real_text_tests {
    use super::*;
    use veyra_layout::LayoutSize;
    use veyra_paint::display::{DisplayItem, DisplayList, GlyphId, ShapedGlyph, TextRun};
    use veyra_paint::{ShapedTextShaper, TextShaper, TinySkiaRasterizer};

    /// Shape `text` with the real shaper, rasterize the run on a
    /// 200x60 transparent canvas, and return (glyph count,
    /// non-blank pixels inside the text rect, rasterizer).
    /// The text rect is x 0..200, y 20..60 (baseline y=40).
    fn rasterize_shaped(text: &str) -> (usize, usize, TinySkiaRasterizer) {
        let shaper = ShapedTextShaper::new();
        let shaped = shaper.shape_text(text, 16.0, "DejaVu Sans", 400);
        let font_path = shaper.font_path("DejaVu Sans", 400);
        assert!(
            font_path.is_some(),
            "DejaVu Sans must resolve to a font file for shaped runs"
        );
        let mut glyphs: Vec<ShapedGlyph> = Vec::with_capacity(shaped.len());
        let mut x = 10.0f32;
        for g in &shaped {
            glyphs.push(ShapedGlyph {
                glyph_id: g.glyph_id,
                x,
                y: 40.0,
                advance: g.advance,
            });
            x += g.advance;
        }
        let run = TextRun {
            glyphs,
            font_size: 16.0,
            font_family: "DejaVu Sans".to_string(),
            font_weight: 400,
            color: PaintColor::BLACK,
            baseline: 40.0,
            font_path,
        };
        let mut list = DisplayList::new(LayoutSize::new(200.0, 60.0));
        list.items.push(DisplayItem::Text { run, shadow: None });
        let mut r = TinySkiaRasterizer::new();
        let px = r.rasterize(&list);
        let mut non_blank = 0;
        for y in 20..60 {
            for x in 0..200 {
                if let Some(p) = px.pixel(x, y) {
                    if p.a > 0 {
                        non_blank += 1;
                    }
                }
            }
        }
        (shaped.len(), non_blank, r)
    }

    #[test]
    fn real_shaped_arabic_renders_joined_glyphs() {
        // NOTE (correction to the original test premise): Arabic
        // joining changes glyph *forms*, not the glyph *count* —
        // "مرحبا" (5 chars) shapes to 5 glyphs, one per char, but
        // with positional forms. A count < char count only happens
        // for ligatures (e.g. lam-alef below). Both are asserted.
        let shaper = ShapedTextShaper::new();
        let word = shaper.shape_text("مرحبا", 16.0, "DejaVu Sans", 400);
        assert_eq!(word.len(), 5, "one glyph per char for مرحبا");
        // Joining forms: at least one in-word glyph differs from
        // the same character shaped in isolation.
        let isolated: Vec<_> = "مرحبا"
            .chars()
            .map(|c| {
                let mut s = c.to_string();
                shaper.shape_text(&s, 16.0, "DejaVu Sans", 400)
            })
            .collect();
        assert!(
            word.iter().zip(isolated.iter()).any(|(w, iso)| {
                iso.len() == 1 && w.glyph_id != iso[0].glyph_id
            }),
            "expected positional (joined) forms to differ from isolated forms"
        );
        // Ligature: lam + alef (2 chars) shape to a single glyph.
        let ligature = shaper.shape_text("لا", 16.0, "DejaVu Sans", 400);
        assert_eq!(
            ligature.len(),
            1,
            "lam-alef ligature must merge 2 chars into 1 glyph, got {}",
            ligature.len()
        );
        // And the joined run rasterizes to real ink.
        let (count, non_blank, r) = rasterize_shaped("مرحبا");
        assert_eq!(count, 5);
        assert!(
            non_blank >= 1,
            "expected ink inside the text rect, got {non_blank} non-blank pixels"
        );
        assert_eq!(r.skipped_glyph_count, 0, "no shaped glyph may be skipped");
        assert_eq!(
            r.font_path_fallback_count, 0,
            "the recorded font file must load; no fallback allowed here"
        );
        assert_eq!(r.missing_font_count, 0);
    }

    #[test]
    fn real_shaped_latin_renders() {
        let (count, non_blank, r) = rasterize_shaped("Hello");
        assert_eq!(count, 5, "Latin has no joining; one glyph per char");
        assert!(
            non_blank >= 1,
            "expected ink inside the text rect, got {non_blank} non-blank pixels"
        );
        assert_eq!(r.skipped_glyph_count, 0, "no shaped glyph may be skipped");
        assert_eq!(r.font_path_fallback_count, 0);
        assert_eq!(r.missing_font_count, 0);
    }

    #[test]
    fn out_of_range_glyph_index_is_skipped_not_panicking() {
        // An index that fits in u16 but exceeds the font's glyph
        // count must be skipped and counted: fontdue indexes the
        // glyph table directly and would panic.
        let run = TextRun {
            glyphs: vec![ShapedGlyph {
                glyph_id: GlyphId::Index(u16::MAX as u32),
                x: 10.0,
                y: 40.0,
                advance: 8.0,
            }],
            font_size: 16.0,
            font_family: "DejaVu Sans".to_string(),
            font_weight: 400,
            color: PaintColor::BLACK,
            baseline: 40.0,
            font_path: None,
        };
        let mut list = DisplayList::new(LayoutSize::new(200.0, 60.0));
        list.items.push(DisplayItem::Text { run, shadow: None });
        let mut r = TinySkiaRasterizer::new();
        let px = r.rasterize(&list);
        assert_eq!(r.skipped_glyph_count, 1);
        assert!(px.is_blank(), "the skipped glyph renders nothing");
    }

    #[test]
    fn unreadable_recorded_font_file_falls_back_and_counts() {
        // A recorded font path that cannot be loaded falls back to
        // the family/weight-resolved font (counted once per path)
        // instead of panicking or rendering with the wrong font
        // silently.
        let shaper = ShapedTextShaper::new();
        let shaped = shaper.shape_text("Hi", 16.0, "DejaVu Sans", 400);
        let mut glyphs: Vec<ShapedGlyph> = Vec::with_capacity(shaped.len());
        let mut x = 10.0f32;
        for g in &shaped {
            glyphs.push(ShapedGlyph {
                glyph_id: g.glyph_id,
                x,
                y: 40.0,
                advance: g.advance,
            });
            x += g.advance;
        }
        let run = TextRun {
            glyphs,
            font_size: 16.0,
            font_family: "DejaVu Sans".to_string(),
            font_weight: 400,
            color: PaintColor::BLACK,
            baseline: 40.0,
            font_path: Some("/nonexistent/font.ttf".to_string()),
        };
        let mut list = DisplayList::new(LayoutSize::new(200.0, 60.0));
        list.items.push(DisplayItem::Text { run, shadow: None });
        let mut r = TinySkiaRasterizer::new();
        let px = r.rasterize(&list);
        assert_eq!(r.font_path_fallback_count, 1);
        // The fallback font is the same DejaVu face family-wise,
        // so the indexed glyphs still render ink.
        let non_blank = (0..200)
            .flat_map(|x| (20..60).map(move |y| (x, y)))
            .filter(|&(x, y)| px.pixel(x, y).is_some_and(|p| p.a > 0))
            .count();
        assert!(non_blank >= 1, "fallback font must still render the run");
    }
}
