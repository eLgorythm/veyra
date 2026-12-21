// Engine-level `input[type=image]` tests (M56 Gate 0):
// `apply_image_sizes` puts the input's node pointer in the
// intrinsic-sizes map for a good src (and NOT for a broken
// src), exactly like the sibling `<img>` — so the input lays
// out 100x100 and the broken one stays 0x0. The shared
// `/img.png` URL is fetched ONCE (img + input dedup by
// (URL, kind) in `collect_resources`).
//
// Uses the same 100x100 PNG fixture as `/page-img.html`.

#![cfg(all(feature = "network", feature = "resources", feature = "js"))]

use veyra_dom::traversal::get_elements_by_tag_name;
use veyra_engine_api::{Config, Engine};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn goto_image_input_page() -> (TestServer, Engine) {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(&srv.url("/page-image-input.html"))
        .unwrap();
    (srv, engine)
}

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} != {b}");
}

#[test]
fn apply_image_sizes_feeds_image_inputs_like_imgs() {
    let (_srv, mut engine) = goto_image_input_page();
    engine.layout(800.0, 600.0);
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let (imgs, inputs) = (
        get_elements_by_tag_name(&doc.root, "img"),
        get_elements_by_tag_name(&doc.root, "input"),
    );
    let tree = engine.layout_tree().expect("layout tree");
    // Good src: both the img and the input are in the map with
    // the decoded 100x100 size.
    let img = tree.find_by_node(&imgs[0]).expect("img box");
    assert_eq!(img.intrinsic_size, Some((100, 100)));
    let inp = tree.find_by_node(&inputs[0]).expect("input box");
    assert_eq!(inp.intrinsic_size, Some((100, 100)));
    // Broken src: NEITHER is in the map (no invented size).
    let img_broken = tree.find_by_node(&imgs[1]).expect("broken img box");
    assert_eq!(img_broken.intrinsic_size, None);
    let inp_broken = tree.find_by_node(&inputs[1]).expect("broken input box");
    assert_eq!(inp_broken.intrinsic_size, None);
}

#[test]
fn image_input_box_matches_img_box() {
    let (_srv, mut engine) = goto_image_input_page();
    engine.layout(800.0, 600.0);
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let (imgs, inputs) = (
        get_elements_by_tag_name(&doc.root, "img"),
        get_elements_by_tag_name(&doc.root, "input"),
    );
    let tree = engine.layout_tree().expect("layout tree");
    // Good pair: both 100x100 (parity).
    let img = tree.find_by_node(&imgs[0]).expect("img box").box_model.content;
    let inp = tree.find_by_node(&inputs[0]).expect("input box").box_model.content;
    approx(img.width, 100.0);
    approx(img.height, 100.0);
    approx(inp.width, 100.0);
    approx(inp.height, 100.0);
    // Broken pair: both 0x0.
    let img_b = tree.find_by_node(&imgs[1]).expect("broken img box").box_model.content;
    let inp_b = tree.find_by_node(&inputs[1]).expect("broken input box").box_model.content;
    approx(img_b.width, 0.0);
    approx(img_b.height, 0.0);
    approx(inp_b.width, 0.0);
    approx(inp_b.height, 0.0);
}

#[test]
fn image_input_shared_url_fetched_once() {
    let (_srv, engine) = goto_image_input_page();
    // The img and the input share /img.png: one Image fetch,
    // not two (dedup by (URL, kind)).
    let img_loads = engine
        .loaded_resources()
        .iter()
        .filter(|r| r.url.ends_with("/img.png"))
        .count();
    assert_eq!(img_loads, 1);
}
