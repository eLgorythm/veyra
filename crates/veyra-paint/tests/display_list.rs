//! Display-list unit tests (M4): paint order, backgrounds,
//! borders, text, clipping, opacity, transforms, shadows,
//! stacking contexts, placeholders. Text is shaped with
//! `FallbackShaper` (glyph id = code point) unless noted.

use veyra_engine_api::{Config, Engine};
use veyra_layout::FixedMeasurer;
use veyra_paint::display::{
    build_display_list, BorderStyle, CornerRadii, DisplayItem, DisplayList, GlyphId, PaintColor,
    Transform,
};
use veyra_paint::text::FallbackShaper;
use veyra_paint::TextShaper;

fn paint(html: &str) -> DisplayList {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    let tree = engine.layout(800.0, 600.0);
    build_display_list(tree, &FixedMeasurer(0.5))
}

fn backgrounds(list: &DisplayList) -> Vec<&DisplayItem> {
    list.items
        .iter()
        .filter(|i| matches!(i, DisplayItem::Background { .. }))
        .collect()
}

fn bg_color(item: &DisplayItem) -> PaintColor {
    match item {
        DisplayItem::Background { color, .. } => *color,
        _ => panic!("not a background"),
    }
}

const RED: PaintColor = PaintColor::new(255, 0, 0, 255);
const GREEN: PaintColor = PaintColor::new(0, 128, 0, 255);
const BLUE: PaintColor = PaintColor::new(0, 0, 255, 255);

#[test]
fn canvas_background_from_html() {
    let list = paint("<body style=\"margin:0\"><div style=\"width:10px;height:10px;background-color:red\"></div></body>");
    // No html/body background: canvas defaults to white.
    let first = &list.items[0];
    assert_eq!(
        first,
        &DisplayItem::Background {
            rect: veyra_layout::LayoutRect::new(0.0, 0.0, 800.0, 600.0),
            color: PaintColor::WHITE,
            radii: CornerRadii::ZERO,
        }
    );
    let list = paint(
        "<html style=\"background-color:red\"><body style=\"margin:0\"></body></html>",
    );
    assert_eq!(bg_color(&list.items[0]), RED);
    // html background wins over body's for the canvas, but the
    // body's own background still paints on the body box (CSS 2.1
    // §14.2: propagation only happens when html has no background).
    let list = paint(
        "<html style=\"background-color:red\"><body style=\"margin:0;background-color:blue\"></body></html>",
    );
    assert_eq!(bg_color(&list.items[0]), RED);
    assert_eq!(list.count_kind("Background"), 2);
}

#[test]
fn canvas_background_from_body_when_html_has_none() {
    let list = paint(
        "<body style=\"margin:0;background-color:blue\"></body>",
    );
    assert_eq!(bg_color(&list.items[0]), BLUE);
    // Body's own background must not paint twice.
    assert_eq!(list.count_kind("Background"), 1);
}

#[test]
fn div_background_rect_and_transparent_skipped() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red\"></div>\
         <div style=\"width:10px;height:10px\"></div></body>",
    );
    let bgs = backgrounds(&list);
    assert_eq!(bgs.len(), 2, "canvas + one div background");
    match bgs[1] {
        DisplayItem::Background { rect, color, .. } => {
            assert_eq!(*color, RED);
            assert!((rect.x - 0.0).abs() < 0.01);
            assert!((rect.y - 0.0).abs() < 0.01);
            assert!((rect.width - 100.0).abs() < 0.01);
            assert!((rect.height - 50.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
}

#[test]
fn border_item_and_none_skipped() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;border:2px solid red\"></div>\
         <div style=\"width:10px;height:10px;border:none\"></div></body>",
    );
    assert_eq!(list.count_kind("Border"), 1);
    match list
        .items
        .iter()
        .find(|i| matches!(i, DisplayItem::Border { .. }))
        .unwrap()
    {
        DisplayItem::Border {
            width,
            style,
            color,
            ..
        } => {
            assert!((*width - 2.0).abs() < 0.01);
            assert_eq!(*style, BorderStyle::Solid);
            assert_eq!(*color, RED);
        }
        _ => unreachable!(),
    }
}

#[test]
fn corner_radii_clamped_to_box() {
    // 100x50 box, 60px radii: scale factor min(100/120, 50/120)
    // = 0.4167 -> every radius 25.
    let radii = CornerRadii {
        top_left: 60.0,
        top_right: 60.0,
        bottom_right: 60.0,
        bottom_left: 60.0,
    }
    .clamped(100.0, 50.0);
    assert!((radii.top_left - 25.0).abs() < 0.01);
    assert!((radii.bottom_right - 25.0).abs() < 0.01);
    // No clamping when radii fit.
    let ok = CornerRadii {
        top_left: 10.0,
        top_right: 10.0,
        bottom_right: 10.0,
        bottom_left: 10.0,
    }
    .clamped(100.0, 50.0);
    assert_eq!(ok.top_left, 10.0);

    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;border-radius:60px\"></div></body>",
    );
    match backgrounds(&list)[1] {
        DisplayItem::Background { radii, .. } => {
            assert!((radii.top_left - 25.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
}

#[test]
fn text_run_from_fragment() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"font-size:16px;color:red\">Hi</div></body>",
    );
    let texts: Vec<&DisplayItem> = list
        .items
        .iter()
        .filter(|i| matches!(i, DisplayItem::Text { .. }))
        .collect();
    assert_eq!(texts.len(), 1);
    match texts[0] {
        DisplayItem::Text { run, shadow } => {
            assert!(shadow.is_none());
            assert_eq!(run.glyphs.len(), 2);
            assert_eq!(run.glyphs[0].glyph_id, GlyphId::CodePoint('H'));
            assert_eq!(run.glyphs[1].glyph_id, GlyphId::CodePoint('i'));
            assert!((run.glyphs[0].advance - 8.0).abs() < 0.01);
            assert_eq!(run.color, RED);
            assert!((run.font_size - 16.0).abs() < 0.01);
            assert!(run.baseline > 0.0);
        }
        _ => unreachable!(),
    }
}

#[test]
fn text_shadow_emitted_before_main_run() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"font-size:16px;color:red;text-shadow:2px 3px black\">Hi</div></body>",
    );
    let texts: Vec<&DisplayItem> = list
        .items
        .iter()
        .filter(|i| matches!(i, DisplayItem::Text { .. }))
        .collect();
    assert_eq!(texts.len(), 2, "shadow run + main run");
    match texts[0] {
        DisplayItem::Text { run, .. } => {
            assert_eq!(run.color, PaintColor::BLACK);
            // Shadow glyphs are offset by (2, 3).
            assert!((run.glyphs[0].x - texts[1].text_run().glyphs[0].x - 2.0).abs() < 0.01);
            assert!((run.glyphs[0].y - texts[1].text_run().glyphs[0].y - 3.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
    match texts[1] {
        DisplayItem::Text { run, .. } => assert_eq!(run.color, RED),
        _ => unreachable!(),
    }
}

trait TextRunExt {
    fn text_run(&self) -> &veyra_paint::TextRun;
}

impl TextRunExt for &DisplayItem {
    fn text_run(&self) -> &veyra_paint::TextRun {
        match self {
            DisplayItem::Text { run, .. } => run,
            _ => panic!("not text"),
        }
    }
}

#[test]
fn clip_push_pop_around_overflow_children() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:20px;overflow:hidden;background-color:red\">\
         <div style=\"width:100px;height:100px;background-color:blue\"></div></div></body>",
    );
    let push = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::PushClip { .. }))
        .expect("PushClip present");
    let pop = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::PopClip))
        .expect("PopClip present");
    assert!(push < pop);
    // The child's blue background is inside the clip.
    let blue = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::Background { color, .. } if *color == BLUE))
        .expect("child background present");
    assert!(push < blue && blue < pop);
    match &list.items[push] {
        DisplayItem::PushClip { rect } => {
            assert!((rect.height - 20.0).abs() < 0.01, "clip = padding box");
        }
        _ => unreachable!(),
    }
}

#[test]
fn opacity_group_push_pop() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;opacity:0.5\"></div></body>",
    );
    let push = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::PushOpacity { .. }))
        .expect("PushOpacity present");
    let pop = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::PopOpacity))
        .expect("PopOpacity present");
    assert!(push < pop);
    match &list.items[push] {
        DisplayItem::PushOpacity { opacity } => assert!((*opacity - 0.5).abs() < 0.01),
        _ => unreachable!(),
    }
    // The div's background is inside the group.
    let red = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::Background { color, .. } if *color == RED))
        .unwrap();
    assert!(push < red && red < pop);
}

#[test]
fn transform_push_pop_and_matrix() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;transform:translate(10px, 20px)\"></div></body>",
    );
    let push = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::PushTransform { .. }))
        .expect("PushTransform present");
    assert!(list
        .items
        .iter()
        .any(|i| matches!(i, DisplayItem::PopTransform)));
    match &list.items[push] {
        DisplayItem::PushTransform { transform } => {
            // translate(10,20) with the default 50% 50% origin:
            // T(origin) * T(10,20) * T(-origin) still translates
            // by (10, 20).
            assert!((transform.e - 10.0).abs() < 0.01);
            assert!((transform.f - 20.0).abs() < 0.01);
            assert!((transform.a - 1.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
}

#[test]
fn transform_parse_matrices() {
    use veyra_css::CssValue;
    let bb = veyra_layout::LayoutRect::new(0.0, 0.0, 100.0, 100.0);
    let rot = Transform::parse(&CssValue::parse("rotate(90deg)"), 16.0, bb);
    assert!(rot.a.abs() < 0.001);
    assert!((rot.b - 1.0).abs() < 0.001);
    assert!((rot.c + 1.0).abs() < 0.001);
    assert!(rot.d.abs() < 0.001);
    let scale = Transform::parse(&CssValue::parse("scale(2, 3)"), 16.0, bb);
    assert!((scale.a - 2.0).abs() < 0.001);
    assert!((scale.d - 3.0).abs() < 0.001);
    let m = Transform::parse(&CssValue::parse("matrix(1, 0, 0, 1, 5, 6)"), 16.0, bb);
    assert!((m.e - 5.0).abs() < 0.001);
    assert!((m.f - 6.0).abs() < 0.001);
    // Functions apply left-to-right: translate then scale.
    let combo = Transform::parse(&CssValue::parse("translate(10px, 0px) scale(2)"), 16.0, bb);
    let (x, _) = combo.apply(0.0, 0.0);
    assert!((x - 10.0).abs() < 0.001);
    let (x2, _) = combo.apply(5.0, 0.0);
    assert!((x2 - 20.0).abs() < 0.001);
    // none -> identity; garbage -> identity (never a panic).
    assert!(Transform::parse(&CssValue::parse("none"), 16.0, bb).is_identity());
    assert!(Transform::parse(&CssValue::parse("bogus(1)"), 16.0, bb).is_identity());
    // Origin wrapping: rotate 90deg about the centre of a
    // 100x50 box maps the centre onto itself.
    let rot = Transform::parse(&CssValue::parse("rotate(90deg)"), 16.0, bb);
    let centred = rot.with_origin(50.0, 25.0);
    let (x, y) = centred.apply(50.0, 25.0);
    assert!((x - 50.0).abs() < 0.01);
    assert!((y - 25.0).abs() < 0.01);
}

#[test]
fn box_shadow_outer_before_background_and_inset_recorded() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;box-shadow:2px 2px 4px black\"></div></body>",
    );
    let shadow = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::BoxShadow { .. }))
        .expect("BoxShadow present");
    let bg = list
        .items
        .iter()
        .position(|i| matches!(i, DisplayItem::Background { color, .. } if *color == RED))
        .unwrap();
    assert!(shadow < bg, "outer shadow paints before the background");
    match &list.items[shadow] {
        DisplayItem::BoxShadow { shadow, .. } => {
            assert!((shadow.offset_x - 2.0).abs() < 0.01);
            assert!((shadow.offset_y - 2.0).abs() < 0.01);
            assert!((shadow.blur - 4.0).abs() < 0.01);
            assert!(!shadow.inset);
        }
        _ => unreachable!(),
    }
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;box-shadow:inset 2px 2px 4px black\"></div></body>",
    );
    match list
        .items
        .iter()
        .find(|i| matches!(i, DisplayItem::BoxShadow { .. }))
        .expect("inset shadow recorded")
    {
        DisplayItem::BoxShadow { shadow, .. } => assert!(shadow.inset),
        _ => unreachable!(),
    }
}

#[test]
fn visibility_hidden_emits_nothing() {
    let list = paint(
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;visibility:hidden\">secret</div>\
         <div style=\"width:10px;height:10px;background-color:blue\"></div></body>",
    );
    // Only canvas + the visible blue div.
    assert_eq!(list.count_kind("Background"), 2);
    assert_eq!(list.count_kind("Text"), 0);
}

#[test]
fn img_and_background_image_are_placeholders() {
    let list = paint(
        "<body style=\"margin:0\"><img alt=\"a photo\" src=\"x.png\" style=\"width:40px;height:30px\">\
         <div style=\"width:10px;height:10px;background-image:url(bg.png)\"></div></body>",
    );
    let holders: Vec<&DisplayItem> = list
        .items
        .iter()
        .filter(|i| matches!(i, DisplayItem::ImagePlaceholder { .. }))
        .collect();
    assert_eq!(holders.len(), 2);
    match holders[0] {
        DisplayItem::ImagePlaceholder { label, rect } => {
            assert_eq!(label, "a photo");
            assert!((rect.width - 40.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
    match holders[1] {
        DisplayItem::ImagePlaceholder { label, .. } => {
            assert!(label.contains("bg.png"), "label carries the url: {label}");
        }
        _ => unreachable!(),
    }
}

#[test]
fn stacking_order_negative_inflow_positive() {
    let list = paint(
        "<body style=\"margin:0\">\
         <div style=\"position:absolute;z-index:-1;width:10px;height:10px;background-color:red\"></div>\
         <div style=\"width:10px;height:10px;background-color:green\"></div>\
         <div style=\"position:absolute;z-index:1;width:10px;height:10px;background-color:blue\"></div>\
         </body>",
    );
    let idx = |c: PaintColor| {
        list.items
            .iter()
            .position(|i| matches!(i, DisplayItem::Background { color, .. } if *color == c))
            .unwrap()
    };
    assert!(idx(RED) < idx(GREEN), "negative z-index first");
    assert!(idx(GREEN) < idx(BLUE), "positive z-index last");
}

#[test]
fn inline_span_background_paints_per_fragment() {
    let list = paint(
        "<body style=\"margin:0\"><p style=\"font-size:16px\">a<span style=\"background-color:red\">b</span>c</p></body>",
    );
    let reds = list
        .items
        .iter()
        .filter(|i| matches!(i, DisplayItem::Background { color, .. } if *color == RED))
        .count();
    assert_eq!(reds, 1, "span background painted once, for its fragment");
    // Three fragments ("a", "b", "c") -> three text runs.
    assert_eq!(list.count_kind("Text"), 3);
}

#[test]
fn fallback_shaper_used_by_build_display_list() {
    // Sanity: the plain builder shapes with the fallback shaper.
    let shaper = FallbackShaper;
    let glyphs = shaper.shape_text("AB", 10.0, "sans-serif", 400);
    assert_eq!(glyphs.len(), 2);
    assert_eq!(glyphs[0].glyph_id, GlyphId::CodePoint('A'));
    assert!((glyphs[0].advance - 5.0).abs() < 0.01);
}
