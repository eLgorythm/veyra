//! Engine-level compositor integration tests (M5): HTML with a
//! scrollable div + opacity/transform elements → composite frames
//! via `Engine::composite_now` / `composite_png`; scrolling moves
//! pixels without re-rasterizing; the scheduler refuses a second
//! frame with no changes; DOM mutation + dirty → new pixels.

use veyra_dom::traversal::get_elements_by_tag_name;
use veyra_engine_api::{Config, Engine};
// `PaintColor` is only used by the `skia` pixel assertions (M6
// drive-by fix: it warned as unused in `--no-default-features` builds).
#[cfg(feature = "skia")]
use veyra_engine_api::PaintColor;

const HTML: &str = "<body style=\"margin:0\">\
    <div id=\"scroller\" style=\"width:100px;height:100px;overflow:hidden\">\
    <div id=\"red\" style=\"width:100px;height:150px;background-color:red\"></div>\
    <div style=\"width:100px;height:150px;background-color:blue\"></div>\
    </div>\
    <div style=\"width:50px;height:50px;background-color:green;opacity:0.5;margin-top:10px\"></div>\
    <div style=\"width:50px;height:50px;background-color:purple;transform:translate(200px,0)\"></div>\
    </body>";

fn load() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", HTML);
    engine
}

/// First `<div>` with `id` in the active document.
fn find_by_id(engine: &mut Engine, id: &str) -> veyra_engine_api::NodeRef {
    let doc = engine
        .browser_mut()
        .active_tab_mut()
        .document
        .as_ref()
        .unwrap()
        .root
        .clone();
    get_elements_by_tag_name(&doc, "div")
        .into_iter()
        .find(|n| n.borrow().get_attribute("id") == Some(id))
        .unwrap_or_else(|| panic!("no div#{id}"))
}

#[test]
fn engine_composite_now_returns_sized_nonblank_frame() {
    let mut engine = load();
    let out = engine.composite_now();
    assert_eq!((out.pixmap.width, out.pixmap.height), (800, 600));
    assert_eq!(out.frame_index, 1);
    #[cfg(feature = "skia")]
    {
        assert!(!out.pixmap.is_blank());
        assert!(out.rasterized_layers >= 1);
        // Scroll content top is red; the opacity green div blends
        // over the white canvas (green channel dominates).
        assert_eq!(out.pixmap.pixel(50, 50).unwrap(), PaintColor::new(255, 0, 0, 255));
        let blended = out.pixmap.pixel(25, 135).unwrap();
        assert_eq!(blended.a, 255);
        assert!(blended.g > blended.r && blended.g > blended.b);
        // The translated purple div lands at x=200.
        assert_eq!(out.pixmap.pixel(225, 185).unwrap(), PaintColor::new(128, 0, 128, 255));
        // Its untransformed position paints nothing but canvas white.
        assert_eq!(out.pixmap.pixel(25, 185).unwrap(), PaintColor::new(255, 255, 255, 255));
    }
    #[cfg(not(feature = "skia"))]
    {
        // No rasterizer: the frame is a blank pixmap of the right
        // size and nothing is rasterized — never fake pixels.
        assert!(out.pixmap.is_blank());
        assert_eq!(out.rasterized_layers, 0);
    }
    let (rasterized, presented, layers) = engine.compositor_stats();
    #[cfg(feature = "skia")]
    assert!(rasterized >= 1);
    #[cfg(not(feature = "skia"))]
    assert_eq!(rasterized, 0);
    assert_eq!(presented, 1);
    assert!(layers >= 2, "root + scroll/opacity/transform layers");
}

#[test]
fn engine_scroll_node_moves_pixels_without_rerasterizing() {
    let mut engine = load();
    let scroller = find_by_id(&mut engine, "scroller");
    let first = engine.composite_now();
    // The frame pixmap is viewport-sized in every build.
    assert!(first.pixmap.width > 0);
    #[cfg(feature = "skia")]
    assert_eq!(first.pixmap.pixel(50, 90).unwrap(), PaintColor::new(255, 0, 0, 255));
    let (rasterized_before, _, _) = engine.compositor_stats();
    // Scroll 100px: probe point changes red -> blue, nothing is
    // re-rasterized.
    assert!(engine.scroll_node(&scroller, 0.0, 100.0));
    let second = engine.composite_now();
    assert_eq!(second.rasterized_layers, 0);
    assert_eq!(engine.compositor_stats().0, rasterized_before);
    #[cfg(feature = "skia")]
    assert_eq!(second.pixmap.pixel(50, 90).unwrap(), PaintColor::new(0, 0, 255, 255));
    // Scrolling past the max clamps (max y = 200): offset 9999
    // behaves like 200 — assert on the layer's scroll state, which
    // is observable without pixels.
    assert!(engine.scroll_node(&scroller, 0.0, 9999.0));
    let third = engine.composite_now();
    assert_eq!(third.rasterized_layers, 0);
    let offset = engine
        .compositor_layers()
        .iter()
        .find_map(|l| l.find_scroll_by_node(&scroller))
        .and_then(|l| l.scroll.as_ref().map(|s| s.offset));
    assert_eq!(offset, Some(veyra_engine_api::LayoutPoint::new(0.0, 200.0)));
    #[cfg(feature = "skia")]
    assert_eq!(third.pixmap.pixel(50, 90).unwrap(), PaintColor::new(0, 0, 255, 255));
    // A node that is not scrollable returns false.
    let red = find_by_id(&mut engine, "red");
    assert!(!engine.scroll_node(&red, 0.0, 10.0));
}

const DOC_HTML: &str = "<body style=\"margin:0\">\
    <div style=\"width:800px;height:300px;background-color:red\"></div>\
    <div style=\"width:800px;height:300px;background-color:blue\"></div>\
    <div style=\"width:50px;height:50px;background-color:green;opacity:0.5\"></div>\
    <div style=\"width:800px;height:300px;background-color:green\"></div>\
    </body>";

/// Document scroll (M88): the root has no clip, so the offset
/// lives on the compositor — the root raster is re-rendered
/// WINDOWED (viewport-sized, never a full-document pixmap) and
/// the layers are rebuilt with the shifted clamp window, so
/// child layers below the old fold get full bounds and scroll
/// into view correctly. The document is 950px tall in a 600px
/// viewport, so doc_max is (0, 350).
#[test]
fn engine_document_scroll_windowed_reraster() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", DOC_HTML);
    let first = engine.composite_now();
    assert_eq!((first.pixmap.width, first.pixmap.height), (800, 600));
    #[cfg(feature = "skia")]
    {
        assert_eq!(first.pixmap.pixel(50, 250).unwrap(), PaintColor::new(255, 0, 0, 255));
        // The opacity div sits at page y 600..650 — off-viewport;
        // the viewport is fully covered by red (0..300) + blue
        // (300..600), so no white shows anywhere yet.
        assert_eq!(first.pixmap.pixel(25, 525).unwrap(), PaintColor::new(0, 0, 255, 255));
    }
    // Scroll 100px: the document offset moved, so the layers
    // are rebuilt with the shifted clamp window and the visible
    // layers re-rasterize — the root (windowed) AND the opacity
    // child (its bounds were empty below the old fold; now
    // full). The probe point flips red -> blue, and the opacity
    // div slides into view, blended.
    assert!(engine.apply_document_scroll(0.0, 100.0));
    let second = engine.composite_now();
    #[cfg(feature = "skia")]
    {
        assert_eq!(second.rasterized_layers, 2, "root + opacity child re-rasterize after the rebuild");
        assert_eq!(second.pixmap.pixel(50, 250).unwrap(), PaintColor::new(0, 0, 255, 255));
        let blended = second.pixmap.pixel(25, 525).unwrap();
        assert_eq!(blended.a, 255);
        assert!(blended.g > blended.r && blended.g > blended.b);
    }
    #[cfg(not(feature = "skia"))]
    assert_eq!(second.rasterized_layers, 0);
    // Scrolling past the max clamps (max y = 350): the root
    // layer's doc_offset is the observable state.
    assert!(engine.apply_document_scroll(0.0, 9999.0));
    let third = engine.composite_now();
    let doc_offset = engine
        .compositor_layers()
        .first()
        .map(|l| l.doc_offset);
    assert_eq!(doc_offset, Some(veyra_engine_api::LayoutPoint::new(0.0, 350.0)));
    #[cfg(feature = "skia")]
    assert_eq!(third.pixmap.pixel(50, 550).unwrap(), PaintColor::new(0, 128, 0, 255));
    // An unchanged document scroll is a no-op: no damage, no
    // frame, no re-raster.
    assert!(engine.apply_document_scroll(0.0, 350.0));
    let fourth = engine.composite_now();
    assert_eq!(fourth.rasterized_layers, 0);
}

#[test]
fn engine_composite_scheduler_refuses_unchanged_frame() {
    let mut engine = load();
    let first = engine.composite_now();
    // No frame requested: nothing due.
    assert!(engine.composite().is_none());
    // Requested, but the budget (16_666 µs) has not elapsed since
    // the frame just presented: still nothing due.
    engine.request_frame();
    assert!(engine.composite().is_none());
    // Forced frame: same pixels, no extra rasterization.
    let second = engine.composite_now();
    assert_eq!(second.pixmap.rgba, first.pixmap.rgba);
    assert_eq!(second.rasterized_layers, 0);
    let (rasterized, presented, _) = engine.compositor_stats();
    assert_eq!(presented, 2);
    #[cfg(feature = "skia")]
    assert!(rasterized >= 1);
    #[cfg(not(feature = "skia"))]
    assert_eq!(rasterized, 0);
}

#[test]
fn engine_composite_png_matches_requested_viewport() {
    let mut engine = load();
    let png = engine.composite_png(400.0, 300.0);
    #[cfg(feature = "skia")]
    {
        let bytes = png.expect("PNG bytes with the skia feature on");
        assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((w, h), (400, 300));
    }
    #[cfg(not(feature = "skia"))]
    {
        assert!(png.is_none(), "no PNG without the skia feature");
    }
}

#[test]
fn engine_composite_reflects_mutation_after_dirty() {
    let mut engine = load();
    let first = engine.composite_now();
    #[cfg(feature = "skia")]
    assert_eq!(first.pixmap.pixel(50, 50).unwrap(), PaintColor::new(255, 0, 0, 255));
    // Direct DOM mutation: the red block becomes yellow.
    {
        let red = find_by_id(&mut engine, "red");
        red.borrow_mut().set_attribute(
            "style",
            "width:100px;height:150px;background-color:yellow",
        );
    }
    engine.mark_styles_dirty();
    let second = engine.composite_now();
    #[cfg(feature = "skia")]
    {
        assert!(second.rasterized_layers >= 1, "mutation must re-rasterize");
        assert_eq!(
            second.pixmap.pixel(50, 50).unwrap(),
            PaintColor::new(255, 255, 0, 255)
        );
    }
    #[cfg(not(feature = "skia"))]
    {
        // Without a rasterizer the frame stays blank, but it is
        // still a well-formed frame of the right size.
        assert_eq!((second.pixmap.width, second.pixmap.height), (800, 600));
        assert!(second.pixmap.is_blank());
        let _ = first;
    }
}
