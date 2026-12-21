//! M47 Phase 2 regression test: dropping the old style map / layout
//! tree / paint list before a style recompute must not serve stale
//! content. Switching tabs must paint the NEW tab (not the previous
//! tab's display list), and the layout tree must be rebuilt exactly
//! once per switch — the drop is a rebuild, not a leak or a loss.

use veyra_engine_api::{Config, DisplayItem, DisplayList, Engine, PaintColor};

const RED: PaintColor = PaintColor::new(255, 0, 0, 255);
const BLUE: PaintColor = PaintColor::new(0, 0, 255, 255);

const HTML_A: &str = "<!doctype html><html><head><style>body { margin: 0; } \
    #box { width: 200px; height: 100px; background-color: #ff0000; }</style></head>\
    <body><div id=\"box\"></div></body></html>";
const HTML_B: &str = "<!doctype html><html><head><style>body { margin: 0; } \
    #box { width: 50px; height: 30px; background-color: #0000ff; }</style></head>\
    <body><div id=\"box\"></div></body></html>";

fn bg_colors(list: &DisplayList) -> Vec<PaintColor> {
    list.items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Background { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

#[test]
fn tab_switch_paints_new_tab_after_style_recompute() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-a", HTML_A);
    let tab_a = engine.browser().active_tab().id;

    // Paint A: canvas background + red box, one layout.
    let colors_a = bg_colors(engine.paint());
    assert!(colors_a.contains(&RED), "tab A list must contain the red box: {colors_a:?}");
    assert!(!colors_a.contains(&BLUE), "tab A list must not contain blue: {colors_a:?}");
    let count_a = engine.layout_count();
    assert_eq!(count_a, 1);

    // Second tab, blue box. Loading it recomputes styles (which
    // drops A's tree + paint list); painting B must show blue only,
    // with exactly one more layout.
    let tab_b = engine.browser_mut().new_tab();
    engine.load_html("test-b", HTML_B);
    let colors_b = bg_colors(engine.paint());
    assert!(colors_b.contains(&BLUE), "tab B list must contain the blue box: {colors_b:?}");
    assert!(!colors_b.contains(&RED), "tab B list must not contain stale red: {colors_b:?}");
    assert_eq!(engine.layout_count(), count_a + 1);

    // Back to A: red again, no blue, exactly one more layout.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    let colors_a2 = bg_colors(engine.paint());
    assert!(colors_a2.contains(&RED), "back on A the list must contain red: {colors_a2:?}");
    assert!(!colors_a2.contains(&BLUE), "back on A the list must not contain stale blue: {colors_a2:?}");
    assert_eq!(engine.layout_count(), count_a + 2);
    let _ = tab_b;
}
