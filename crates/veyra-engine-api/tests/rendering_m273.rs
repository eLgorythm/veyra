//! M273 Fase 1-2: per-context rendering policy + lite deferral
//! with hook-forced geometry identical to normal mode.
use veyra_engine_api::{Config, Engine, RenderingMode};

const HTML: &str = "<body style=\"margin:0\"><div id=a style=\"width:100px;height:40px;margin-left:10px\">x</div></body>";
const RECT: &str = "(()=>{const r=document.getElementById('a').getBoundingClientRect();return [r.x,r.y,r.width,r.height,document.getElementById('a').offsetWidth,getComputedStyle(document.getElementById('a')).width].join(',')})()";

#[cfg(feature = "js")]
#[test]
fn lite_defers_layout_until_geometry_read() {
    let mut e = Engine::new(Config::default());
    e.set_rendering_mode("default", RenderingMode::HeadlessLite).unwrap();
    e.load_html("test", HTML);
    let before = e.layout_count();
    let _ = e.evaluate_js("1+1");
    assert_eq!(e.layout_count(), before, "lite evaluate must not lay out");
    let (deferred, forced) = e.rendering_counters("default");
    assert!(deferred >= 1, "deferred counted: {deferred}");
    assert_eq!(forced, 0);
    let v = e.evaluate_js(RECT).unwrap();
    let (_, forced) = e.rendering_counters("default");
    assert!(forced >= 1, "geometry read forces: {forced}");
    assert_eq!(format!("{v:?}"), format!("{:?}", e.evaluate_js(RECT).unwrap()));
}

#[cfg(feature = "js")]
#[test]
fn lite_geometry_oracle_matches_normal() {
    let mut normal = Engine::new(Config::default());
    normal.load_html("test", HTML);
    let expected = format!("{:?}", normal.evaluate_js(RECT).unwrap());
    let mut lite = Engine::new(Config::default());
    lite.set_rendering_mode("default", RenderingMode::HeadlessLite).unwrap();
    lite.load_html("test", HTML);
    // Mutate without geometry, then read in a later evaluate.
    let _ = lite.evaluate_js("document.getElementById('a').style.width='150px'");
    let got = format!("{:?}", lite.evaluate_js(RECT).unwrap());
    let mut normal2 = Engine::new(Config::default());
    normal2.load_html("test", HTML);
    let _ = normal2.evaluate_js("document.getElementById('a').style.width='150px'");
    assert_eq!(got, format!("{:?}", normal2.evaluate_js(RECT).unwrap()));
    assert_ne!(got, expected);
}

#[test]
fn policy_is_per_context_and_unknown_mode_rejected() {
    let mut e = Engine::new(Config::default());
    let ctx = e.create_browser_context_with_mode(RenderingMode::HeadlessLite);
    assert_eq!(e.rendering_mode(&ctx), RenderingMode::HeadlessLite);
    assert_eq!(e.rendering_mode("default"), RenderingMode::Normal);
    assert!(e.set_rendering_mode("nope", RenderingMode::HeadlessLite).is_err());
    assert!(RenderingMode::parse("turbo").is_err());
    assert_eq!(RenderingMode::parse("headless-lite").unwrap(), RenderingMode::HeadlessLite);
}

#[test]
fn lite_releases_visual_state_after_output() {
    let mut e = Engine::new(Config::default());
    e.set_rendering_mode("default", RenderingMode::HeadlessLite).unwrap();
    e.load_html("test", HTML);
    let _ = e.evaluate_js("1+1");
    assert!(!e.compositor_allocated(), "no compositor before output");
    let frame = e.composite_now();
    assert!(frame.pixmap.width > 0);
    assert!(!e.compositor_allocated(), "released after output");
    assert!(e.display_list().is_none(), "display list released");
    // Second output rebuilds correctly (oracle vs normal).
    let mut n = Engine::new(Config::default());
    n.load_html("test", HTML);
    assert_eq!(e.composite_now().pixmap.rgba, n.composite_now().pixmap.rgba);
    assert!(n.compositor_allocated(), "normal retains");
}

#[test]
fn lite_metrics_exposed() {
    let mut e = Engine::new(Config::default());
    e.set_rendering_mode("default", RenderingMode::HeadlessLite).unwrap();
    e.load_html("test", HTML);
    let _ = e.evaluate_js("document.getElementById('a').style.width='120px'");
    let _ = e.evaluate_js(RECT);
    let _ = e.composite_now();
    let tab = e.browser().active_tab().id;
    let m: std::collections::HashMap<_, _> = e.performance_metrics(tab).into_iter().collect();
    for k in ["LayoutExecution","PaintExecution","PaintSkipped","CompositingExecution",
              "CompositingSkipped","LayoutForcedOutput","RenderingCpuMs","ProcessRssMb"] {
        assert!(m.contains_key(k), "missing {k}");
    }
    assert!(m["CompositingExecution"] >= 1.0);
    assert!(m["LayoutForcedOutput"] >= 1.0);
    assert_eq!(m["CompositorAllocated"], 0.0);
}
