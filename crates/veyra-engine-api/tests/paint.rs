//! Engine-level paint integration tests (M4): HTML + `<style>` +
//! inline styles → display list via `Engine::paint`; PNG output via
//! `Engine::paint_png`; dirty-flag invalidation and no-rebuild.

use veyra_dom::traversal::get_elements_by_tag_name;
use veyra_engine_api::{Config, Engine};

#[test]
fn engine_paint_returns_matching_background_and_text() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<style>div{width:200px;height:50px}</style>\
         <body style=\"margin:0\">\
         <div style=\"background-color:red;font-size:16px\">Hi</div></body>",
    );
    let list = engine.paint();
    assert!(!list.is_empty());
    assert_eq!(list.size.width, 800.0);
    assert_eq!(list.size.height, 600.0);
    // Canvas background first, then the red div background.
    let bgs: Vec<_> = list
        .items
        .iter()
        .filter(|i| matches!(i, veyra_engine_api::DisplayItem::Background { .. }))
        .collect();
    assert_eq!(bgs.len(), 2);
    match bgs[1] {
        veyra_engine_api::DisplayItem::Background { rect, color, .. } => {
            assert_eq!(*color, veyra_engine_api::PaintColor::new(255, 0, 0, 255));
            assert!((rect.width - 200.0).abs() < 0.01);
            assert!((rect.height - 50.0).abs() < 0.01);
        }
        _ => unreachable!(),
    }
    // One text run for "Hi".
    let texts = list.count_kind("Text");
    assert_eq!(texts, 1);
    assert!(engine.display_list().is_some());
}

#[test]
fn engine_paint_png_returns_png_with_right_dimensions() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red\"></div></body>",
    );
    let png = engine.paint_png(800.0, 600.0);
    #[cfg(feature = "skia")]
    {
        let bytes = png.expect("PNG bytes with the skia feature on");
        assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((w, h), (800, 600));
    }
    #[cfg(not(feature = "skia"))]
    {
        assert!(png.is_none(), "no PNG without the skia feature");
    }
}

#[test]
fn engine_paint_no_rebuild_without_changes() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:100px;height:10px;background-color:red\"></div></body>",
    );
    let _ = engine.paint();
    assert_eq!(engine.paint_count(), 1);
    // Second paint with no changes: no rebuild.
    let _ = engine.paint();
    assert_eq!(engine.paint_count(), 1);
    // Explicit paint invalidation: rebuild once.
    engine.mark_paint_dirty();
    let _ = engine.paint();
    assert_eq!(engine.paint_count(), 2);
}

#[test]
fn engine_paint_reflects_mutation_after_dirty() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:100px;height:10px;background-color:red\"></div></body>",
    );
    let _ = engine.paint();
    assert_eq!(engine.paint_count(), 1);
    // Direct DOM mutation: change the background to blue.
    {
        let doc = engine
            .browser_mut()
            .active_tab_mut()
            .document
            .as_ref()
            .unwrap()
            .root
            .clone();
        let divs = get_elements_by_tag_name(&doc, "div");
        divs[0].borrow_mut().set_attribute(
            "style",
            "width:100px;height:10px;background-color:blue",
        );
    }
    engine.mark_styles_dirty();
    engine.mark_paint_dirty();
    let (blue, red) = {
        let list = engine.paint();
        let blue = list.items.iter().any(|i| {
            matches!(i, veyra_engine_api::DisplayItem::Background { color, .. }
                if *color == veyra_engine_api::PaintColor::new(0, 0, 255, 255))
        });
        let red = list.items.iter().any(|i| {
            matches!(i, veyra_engine_api::DisplayItem::Background { color, .. }
                if *color == veyra_engine_api::PaintColor::new(255, 0, 0, 255))
        });
        (blue, red)
    };
    assert_eq!(engine.paint_count(), 2);
    assert!(blue, "repaint shows the new blue background");
    assert!(!red, "old red background is gone");
}

#[test]
fn engine_paint_png_after_paint_uses_requested_viewport() {
    // Regression test: `paint()` at the default 800x600 viewport caches a
    // display list; a later `paint_png(400, 300)` must rebuild for the new
    // viewport instead of returning a stale 800x600 PNG.
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:40px;height:40px;background-color:red\"></div></body>",
    );
    let list = engine.paint();
    assert_eq!((list.size.width, list.size.height), (800.0, 600.0));
    let png = engine.paint_png(400.0, 300.0);
    #[cfg(feature = "skia")]
    {
        let bytes = png.expect("PNG bytes with the skia feature on");
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((w, h), (400, 300));
        assert_eq!(
            (engine.display_list().unwrap().size.width, engine.display_list().unwrap().size.height),
            (400.0, 300.0)
        );
    }
    #[cfg(not(feature = "skia"))]
    {
        assert!(png.is_none(), "no PNG without the skia feature");
    }
}
