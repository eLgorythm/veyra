//! Engine-level responsive tests (M12 Fase B): `@media`
//! evaluation against the viewport, the `Engine::resize` path
//! (layout always dirty, styles dirty only with media-dependent
//! rules, same-size resize is a no-op), pixels after resize, and
//! `window.innerWidth` / `window.innerHeight` following the
//! viewport.

use veyra_dom::traversal::{get_element_by_id, get_elements_by_tag_name};
use veyra_engine_api::{Config, Engine};
#[cfg(feature = "skia")]
use veyra_engine_api::PaintColor;

const FLEX_HTML: &str = "<body style=\"margin:0\">\
    <style>\
    #row { display: flex; }\
    #a, #b { width: 200px; height: 50px; }\
    #a { background-color: red; }\
    #b { background-color: blue; }\
    @media (max-width: 500px) { #row { flex-direction: column; } }\
    </style>\
    <div id=\"row\"><div id=\"a\"></div><div id=\"b\"></div></div>\
    </body>";

const FLEX_HTML_NO_MEDIA: &str = "<body style=\"margin:0\">\
    <style>\
    #row { display: flex; }\
    #a, #b { width: 200px; height: 50px; }\
    #a { background-color: red; }\
    #b { background-color: blue; }\
    </style>\
    <div id=\"row\"><div id=\"a\"></div><div id=\"b\"></div></div>\
    </body>";

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

/// Content rect (x, y, width, height) of `#id` in the last layout tree.
fn rect_of(engine: &mut Engine, id: &str) -> (f32, f32, f32, f32) {
    let doc = engine
        .browser()
        .active_tab()
        .document
        .as_ref()
        .unwrap()
        .root
        .clone();
    let node = get_element_by_id(&doc, id).unwrap_or_else(|| panic!("no #{id}"));
    let tree = engine.layout_tree().expect("layout tree missing");
    let box_node = tree
        .find_by_node(&node)
        .unwrap_or_else(|| panic!("no layout box for #{id}"));
    let r = box_node.box_model.content;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn media_resize_switches_flex_row_to_column() {
    let mut engine = engine_with(FLEX_HTML);
    // 800px: row — a at (0,0), b at (200,0), both 200x50.
    engine.layout(800.0, 600.0);
    assert_eq!(rect_of(&mut engine, "a"), (0.0, 0.0, 200.0, 50.0));
    assert_eq!(rect_of(&mut engine, "b"), (200.0, 0.0, 200.0, 50.0));
    let v_before = engine.style_version();
    // Resize below the 500px breakpoint: column — b drops under a.
    engine.resize(400.0, 600.0);
    engine.layout(400.0, 600.0);
    assert_eq!(rect_of(&mut engine, "a"), (0.0, 0.0, 200.0, 50.0));
    assert_eq!(rect_of(&mut engine, "b"), (0.0, 50.0, 200.0, 50.0));
    // Media-dependent rules: styles were recomputed on resize.
    assert!(engine.style_version() > v_before);
    // And back: row again.
    engine.resize(800.0, 600.0);
    engine.layout(800.0, 600.0);
    assert_eq!(rect_of(&mut engine, "b"), (200.0, 0.0, 200.0, 50.0));
}

#[test]
fn direct_layout_with_new_size_behaves_like_resize() {
    // A direct `layout(w, h)` with a new size must evaluate
    // media against the new viewport — no `resize()` call needed.
    let mut engine = engine_with(FLEX_HTML);
    engine.layout(400.0, 600.0);
    assert_eq!(rect_of(&mut engine, "b"), (0.0, 50.0, 200.0, 50.0));
}

#[test]
fn resize_without_media_rules_does_not_recompute_styles() {
    let mut engine = engine_with(FLEX_HTML_NO_MEDIA);
    engine.layout(800.0, 600.0);
    let v_before = engine.style_version();
    let layouts_before = engine.layout_count();
    engine.resize(400.0, 600.0);
    // Styles untouched by the resize…
    assert_eq!(engine.style_version(), v_before);
    engine.layout(400.0, 600.0);
    assert_eq!(engine.style_version(), v_before);
    // …but layout ran exactly once for the new viewport, and the
    // row geometry is unchanged (no media rule to flip it).
    assert_eq!(engine.layout_count(), layouts_before + 1);
    assert_eq!(rect_of(&mut engine, "b"), (200.0, 0.0, 200.0, 50.0));
}

#[test]
fn resize_to_same_viewport_is_noop() {
    let mut engine = engine_with(FLEX_HTML);
    engine.layout(800.0, 600.0);
    let v_before = engine.style_version();
    let layouts_before = engine.layout_count();
    engine.resize(800.0, 600.0);
    assert_eq!(engine.style_version(), v_before);
    assert_eq!(engine.layout_count(), layouts_before);
    // A layout call after the no-op resize reuses the cached tree.
    engine.layout(800.0, 600.0);
    assert_eq!(engine.layout_count(), layouts_before);
}

#[test]
fn resize_paints_new_layout() {
    let mut engine = engine_with(FLEX_HTML);
    engine.layout(800.0, 600.0);
    #[cfg(feature = "skia")]
    {
        let first = engine.composite_now();
        // b (blue) is at x 200..400, y 0..50.
        assert_eq!(
            first.pixmap.pixel(250, 25).unwrap(),
            PaintColor::new(0, 0, 255, 255)
        );
    }
    engine.resize(400.0, 600.0);
    engine.layout(400.0, 600.0);
    #[cfg(feature = "skia")]
    {
        let second = engine.composite_now();
        // b moved to x 0..200, y 50..100: (250,25) is canvas white,
        // (25,75) is blue.
        assert_eq!(
            second.pixmap.pixel(250, 25).unwrap(),
            PaintColor::new(255, 255, 255, 255)
        );
        assert_eq!(
            second.pixmap.pixel(25, 75).unwrap(),
            PaintColor::new(0, 0, 255, 255)
        );
    }
    #[cfg(not(feature = "skia"))]
    {
        // No rasterizer: the resize still re-laid out (geometry
        // above proves it) — never fake pixels.
        let _ = engine.composite_now();
    }
}

#[test]
#[cfg(feature = "js")]
fn window_inner_width_follows_resize() {
    fn text_of(engine: &Engine, id: &str) -> Option<String> {
        let doc = engine.browser().active_tab().document.as_ref()?;
        let node = get_element_by_id(&doc.root, id)?;
        Some(veyra_dom::text_content(&node))
    }
    let html = "<body><div id=\"w\"></div>\
        <script>document.getElementById('w').textContent = window.innerWidth + 'x' + window.innerHeight;</script>\
        </body>";
    let mut engine = engine_with(html);
    assert_eq!(text_of(&engine, "w").as_deref(), Some("800x600"));
    engine.resize(400.0, 300.0);
    // Scripts run once per load; reload to re-run the probe script
    // against the new viewport (the viewport itself survives the
    // reload — `load_html` does not touch it).
    engine.load_html("test", html);
    assert_eq!(text_of(&engine, "w").as_deref(), Some("400x300"));
}

#[test]
fn resize_sweep_returns_to_same_geometry() {
    // Fase C: same viewport → same geometry, at every width in
    // the sweep — a resize must be a pure function of the
    // viewport, with no drift across revisits.
    let mut engine = engine_with(FLEX_HTML);
    engine.layout(800.0, 600.0);
    let first_a = rect_of(&mut engine, "a");
    let first_b = rect_of(&mut engine, "b");
    for w in [400.0, 1200.0, 800.0, 400.0, 800.0] {
        engine.resize(w, 600.0);
        engine.layout(w, 600.0);
    }
    assert_eq!(rect_of(&mut engine, "a"), first_a);
    assert_eq!(rect_of(&mut engine, "b"), first_b);
    // The 400px geometry is stable across revisits too.
    engine.resize(400.0, 600.0);
    engine.layout(400.0, 600.0);
    let b400 = rect_of(&mut engine, "b");
    assert_eq!(b400, (0.0, 50.0, 200.0, 50.0));
    engine.resize(800.0, 600.0);
    engine.layout(800.0, 600.0);
    engine.resize(400.0, 600.0);
    engine.layout(400.0, 600.0);
    assert_eq!(rect_of(&mut engine, "b"), b400);
}

#[test]
fn layout_count_starts_at_zero_and_tracks_passes() {
    // Guard for the no-op test above: `layout_count` is a real
    // pass counter, not a constant.
    let mut engine = engine_with(FLEX_HTML_NO_MEDIA);
    assert_eq!(engine.layout_count(), 0);
    engine.layout(800.0, 600.0);
    assert_eq!(engine.layout_count(), 1);
    let _ = get_elements_by_tag_name;
}
