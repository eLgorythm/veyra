#![cfg(all(feature = "js", feature = "skia"))]
use veyra_engine_api::embed::{Embed, EmbedCookie, EmbedValue, EMBED_METHODS};
#[test]
fn facade_surface_30_to_50_no_leakage() {
    assert!((30..=50).contains(&EMBED_METHODS.len()), "{}", EMBED_METHODS.len());
    let src = include_str!("../src/embed.rs");
    for banned in ["NodeRef","LayoutTree","DisplayList","JsValue)","ComputedStyle","StyleMap","Browser","Pixmap"] {
        // signatures must not expose internals (imports of JsValue for mapping are private use)
        for line in src.lines().filter(|l| l.contains("pub fn")) {
            assert!(!line.contains(banned), "leak {banned}: {line}");
        }
    }
}
#[test]
fn two_context_isolation_oracle() {
    let mut e = Embed::new();
    let a = e.create_context("normal").unwrap();
    let b = e.create_context("headless-lite").unwrap();
    assert_eq!(e.context_count(), 3);
    let pa = e.create_page(a).unwrap();
    let pb = e.create_page(b).unwrap();
    let html = "<title>T</title><body><h1 id=x>hi</h1><button id=btn onclick=\"window.__c=1\">b</button>";
    e.load_html(pa, "https://a.example/", html).unwrap();
    e.load_html(pb, "https://b.example/", html).unwrap();
    e.evaluate(pa, "localStorage.setItem('k','A')").unwrap();
    e.evaluate(pb, "localStorage.setItem('k','B')").unwrap();
    assert_eq!(e.evaluate(pa, "localStorage.getItem('k')").unwrap(), EmbedValue::String("A".into()));
    assert_eq!(e.evaluate(pb, "localStorage.getItem('k')").unwrap(), EmbedValue::String("B".into()));
    e.set_cookie(a, EmbedCookie{name:"s".into(),value:"1".into(),domain:"a.example".into()}).unwrap();
    assert_eq!(e.cookies(a).unwrap().len(), 1);
    assert_eq!(e.cookies(b).unwrap().len(), 0);
    assert!(e.click(pa, "#btn").unwrap());
    assert_eq!(e.evaluate(pa, "window.__c").unwrap(), EmbedValue::Number(1.0));
    assert_eq!(e.title(pb).unwrap(), "T");
    assert!(e.screenshot_png(pb).unwrap().starts_with(b"\x89PNG"));
    assert!(e.print_pdf(pa).unwrap().starts_with(b"%PDF"));
    assert!(e.create_context("turbo").is_err());
    e.dispose_context(b).unwrap();
    assert!(e.title(pb).is_err());
}
