// External embedder example: only the embed facade, no internals.
use veyra_engine_api::embed::{Embed, EmbedValue};
fn main() {
    let mut veyra = Embed::new();
    let a = veyra.create_context("normal").unwrap();
    let b = veyra.create_context("headless-lite").unwrap();
    let pa = veyra.create_page(a).unwrap();
    let pb = veyra.create_page(b).unwrap();
    let html = "<title>T</title><body><h1 id=x>hi</h1><script>localStorage.setItem('k',location.hostname)</script>";
    veyra.load_html(pa, "https://a.example/", html).unwrap();
    veyra.load_html(pb, "https://b.example/", html).unwrap();
    assert_eq!(veyra.query_text(pa, "#x").unwrap().as_deref(), Some("hi"));
    assert_eq!(veyra.evaluate(pa, "localStorage.getItem('k')").unwrap(),
               EmbedValue::String("a.example".into()));
    assert_eq!(veyra.evaluate(pb, "localStorage.getItem('k')").unwrap(),
               EmbedValue::String("b.example".into()));
    let png = veyra.screenshot_png(pa).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    println!("embedder ok: {} methods, png {} bytes", Embed::methods().len(), png.len());
}
