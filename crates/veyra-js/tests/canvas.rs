//! M85: `HTMLCanvasElement` + `CanvasRenderingContext2D`
//! Tier 1 unit tests. Shape: the harness helpers of
//! `crypto.rs` (`BoaRuntime::new(&doc)` + `eval_*`); all
//! canvas work is synchronous, so no job drain is needed.
//! Pixel truth comes from `getImageData` (the only honest
//! pixel read — the gate harness has no PNG decoder) and
//! from the `toDataURL` base64 prefix (`iVBORw0KGgo` is the
//! PNG magic, base64).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "canvas_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a boolean: {other:?}"),
    }
}

fn eval_throws(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(
        rt,
        &format!(
            "(() => {{ try {{ {expr}; return 'no-throw'; }} catch (e) {{ return e.name + ': ' + e.message; }} }})()"
        ),
    )
}

/// Fresh 10×10 canvas in the document, bound to `c` and its
/// 2d context to `x`.
fn setup(rt: &mut BoaRuntime) {
    eval(
        rt,
        "var c = document.createElement('canvas'); c.width = 10; c.height = 10; \
         document.body.appendChild(c); var x = c.getContext('2d');",
    );
}

/// `getImageData` pixel at (px,py) as `r,g,b,a` joined.
fn pixel(rt: &mut BoaRuntime, px: i32, py: i32) -> String {
    eval_str(
        rt,
        &format!(
            "(() => {{ const d = x.getImageData({px}, {py}, 1, 1).data; \
             return d[0] + ',' + d[1] + ',' + d[2] + ',' + d[3]; }})()"
        ),
    )
}

#[test]
fn canvas_present_and_shaped() {
    let mut rt = new_rt();
    setup(&mut rt);
    assert_eq!(
        eval_str(
            &mut rt,
            "[typeof HTMLCanvasElement, typeof c.getContext, \
             c.getContext('2d') === x, c.width, c.height, c.constructor.name].join('|')"
        ),
        "function|function|true|10|10|HTMLCanvasElement"
    );
    // `getContext('webgl')` / unknown ids return `null`
    // (checked with `===`, not `join` — `[null].join()`
    // stringifies to `""`).
    assert!(eval_bool(&mut rt, "c.getContext('webgl') === null"));
    assert!(eval_bool(&mut rt, "c.getContext('webgl2') === null"));
    assert!(eval_bool(&mut rt, "c.getContext('foo') === null"));
    // A bare canvas defaults to 300×150 (spec).
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const b = document.createElement('canvas'); \
             return b.width + 'x' + b.height; })()"
        ),
        "300x150"
    );
    // Options are accepted and ignored; identity holds.
    assert!(eval_bool(
        &mut rt,
        "c.getContext('2d', {alpha: false}) === x"
    ));
}

#[test]
fn fill_rect_pixels() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(&mut rt, "x.fillStyle = '#ff0000'; x.fillRect(2, 2, 4, 4);");
    assert_eq!(pixel(&mut rt, 3, 3), "255,0,0,255");
    assert_eq!(pixel(&mut rt, 0, 0), "0,0,0,0");
    assert_eq!(pixel(&mut rt, 6, 6), "0,0,0,0");
    // Negative width flips the rect (spec).
    eval(&mut rt, "x.fillRect(9, 9, -2, -2);");
    assert_eq!(pixel(&mut rt, 8, 8), "255,0,0,255");
    // Non-finite args are a no-op, not a throw.
    assert_eq!(eval_throws(&mut rt, "x.fillRect(NaN, 0, 5, 5)"), "no-throw");
}

#[test]
fn clear_rect_erases() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "x.fillStyle = 'red'; x.fillRect(0, 0, 10, 10); x.clearRect(2, 2, 4, 4);",
    );
    assert_eq!(pixel(&mut rt, 3, 3), "0,0,0,0");
    assert_eq!(pixel(&mut rt, 0, 0), "255,0,0,255");
}

#[test]
fn fill_style_parsing_and_getter() {
    let mut rt = new_rt();
    setup(&mut rt);
    // Default is opaque black.
    assert_eq!(eval_str(&mut rt, "x.fillStyle"), "#000000");
    // Invalid strings are ignored (previous colour kept).
    eval(&mut rt, "x.fillStyle = 'not-a-color';");
    assert_eq!(eval_str(&mut rt, "x.fillStyle"), "#000000");
    // Non-strings convert via WebIDL DOMString (M240 pin
    // flip: the M85 test pinned the old ignore-non-strings
    // behaviour; spec conversion applies the colour).
    eval(&mut rt, "x.fillStyle = {toString: () => '#00ff00'};");
    assert_eq!(eval_str(&mut rt, "x.fillStyle"), "#00ff00");
    // rgb() parses; the getter serialises back to hex.
    eval(&mut rt, "x.fillStyle = 'rgb(0, 128, 0)'; x.fillRect(0, 0, 1, 1);");
    assert_eq!(eval_str(&mut rt, "x.fillStyle"), "#008000");
    assert_eq!(pixel(&mut rt, 0, 0), "0,128,0,255");
    // rgba() with alpha blends over transparency.
    eval(
        &mut rt,
        "x.fillStyle = 'rgba(0, 0, 255, 0.5)'; x.fillRect(5, 5, 1, 1);",
    );
    assert_eq!(pixel(&mut rt, 5, 5), "0,0,255,128");
}

#[test]
fn stroke_diagonal_and_fill_triangle() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "x.strokeStyle = 'blue'; x.beginPath(); x.moveTo(0, 0); x.lineTo(9, 9); x.stroke();",
    );
    assert_eq!(pixel(&mut rt, 5, 5), "0,0,255,255");
    assert_eq!(pixel(&mut rt, 0, 9), "0,0,0,0");
    // Empty path strokes nothing (no-op, no throw).
    assert_eq!(eval_throws(&mut rt, "x.beginPath(); x.stroke();"), "no-throw");
    eval(
        &mut rt,
        "x.fillStyle = 'red'; x.beginPath(); x.moveTo(0, 0); x.lineTo(9, 0); \
         x.lineTo(0, 9); x.closePath(); x.fill();",
    );
    assert_eq!(pixel(&mut rt, 2, 2), "255,0,0,255");
    // (8,8) is ON the diagonal stroke (still blue) — check a
    // pixel outside both the triangle and the diagonal.
    assert_eq!(pixel(&mut rt, 9, 5), "0,0,0,0");
}

#[test]
fn save_restore_transform_and_colour() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "x.fillStyle = 'red'; x.save(); x.translate(5, 0); \
         x.fillStyle = 'blue'; x.fillRect(0, 0, 2, 2); x.restore(); \
         x.fillRect(0, 0, 2, 2);",
    );
    assert_eq!(pixel(&mut rt, 6, 1), "0,0,255,255");
    assert_eq!(pixel(&mut rt, 1, 1), "255,0,0,255");
    // Restore on an empty stack is a no-op, not a throw.
    assert_eq!(eval_throws(&mut rt, "x.restore();"), "no-throw");
    // save/restore does NOT restore the path (spec). The line
    // sits at y=0.5 so the 1px stroke fully covers row 0 (a
    // stroke centred on y=0 only half-covers it — and row 0
    // here already holds the blue rect, so a half-cover would
    // blend).
    eval(
        &mut rt,
        "x.beginPath(); x.moveTo(0, 0.5); x.lineTo(9, 0.5); x.save(); x.restore(); \
         x.strokeStyle = 'red'; x.stroke();",
    );
    assert_eq!(pixel(&mut rt, 5, 0), "255,0,0,255");
}

#[test]
fn scale_translate_rotate() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "x.fillStyle = 'red'; x.save(); x.scale(2, 2); x.fillRect(0, 0, 2, 2); x.restore();",
    );
    assert_eq!(pixel(&mut rt, 3, 3), "255,0,0,255");
    assert_eq!(pixel(&mut rt, 4, 4), "0,0,0,0");
    eval(
        &mut rt,
        "x.clearRect(0, 0, 10, 10); x.save(); x.translate(10, 0); \
         x.rotate(Math.PI / 2); x.fillRect(0, 0, 5, 5); x.restore();",
    );
    // CTM = translate(10,0) ∘ rotate(90°): (x,y) → (10−y, x).
    assert_eq!(pixel(&mut rt, 7, 2), "255,0,0,255");
    assert_eq!(pixel(&mut rt, 2, 2), "0,0,0,0");
}

#[test]
fn width_setter_resets_bitmap_and_state() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "x.fillStyle = 'red'; x.translate(5, 0); x.fillRect(0, 0, 10, 10);",
    );
    assert_eq!(pixel(&mut rt, 6, 1), "255,0,0,255");
    // Resize blanks the bitmap AND clears the transform.
    eval(&mut rt, "c.width = 20;");
    assert_eq!(eval_num(&mut rt, "c.width"), 20.0);
    assert_eq!(pixel(&mut rt, 6, 1), "0,0,0,0");
    eval(&mut rt, "x.fillStyle = 'red'; x.fillRect(0, 0, 2, 2);");
    assert_eq!(pixel(&mut rt, 1, 1), "255,0,0,255");
    assert_eq!(pixel(&mut rt, 6, 1), "0,0,0,0");
    // The context object survives the reset (spec).
    assert!(eval_bool(&mut rt, "c.getContext('2d') === x"));
    // setAttribute resizes too (same reset, via the snapshot).
    eval(&mut rt, "c.setAttribute('width', '10');");
    assert_eq!(eval_num(&mut rt, "c.width"), 10.0);
    assert_eq!(pixel(&mut rt, 1, 1), "0,0,0,0");
}

#[test]
fn width_setter_validation() {
    let mut rt = new_rt();
    setup(&mut rt);
    // Out-of-range / non-finite values are ignored (spec).
    eval(&mut rt, "c.width = -1; c.height = 2147483648; c.width = NaN;");
    assert_eq!(eval_num(&mut rt, "c.width"), 10.0);
    assert_eq!(eval_num(&mut rt, "c.height"), 10.0);
    // Fractional values floor.
    eval(&mut rt, "c.width = 20.7;");
    assert_eq!(eval_num(&mut rt, "c.width"), 20.0);
    // Oversize throws RangeError and leaves the attribute alone
    // (2,000,000 × 10 = 20M px > the 2^24 cap).
    assert!(
        eval_throws(&mut rt, "c.width = 2000000;").starts_with("RangeError:"),
        "oversize width throws RangeError"
    );
    assert_eq!(eval_num(&mut rt, "c.width"), 20.0);
}

#[test]
fn get_image_data_shape_and_errors() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(&mut rt, "x.fillStyle = 'red'; x.fillRect(3, 3, 2, 2);");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = x.getImageData(3, 3, 2, 2); \
             return d.width + 'x' + d.height + ':' + d.data.length + ':' + \
             d.data[0] + ',' + d.data[3] + ',' + d.data[4]; })()"
        ),
        "2x2:16:255,255,255"
    );
    // Out-of-bounds reads are transparent (spec).
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = x.getImageData(-1, -1, 2, 2).data; \
             return d[0] + ',' + d[3] + ',' + d[12] + ',' + d[15]; })()"
        ),
        "0,0,0,0"
    );
    // Zero-size reads throw IndexSizeError (HTML Standard,
    // getImageData step 1: "If either the sw or sh arguments
    // are zero, then throw an IndexSizeError DOMException").
    assert!(
        eval_throws(&mut rt, "x.getImageData(0, 0, 0, 5)")
            .starts_with("IndexSizeError:")
    );
    assert!(
        eval_throws(&mut rt, "x.getImageData(0, 0, 5, 0)")
            .starts_with("IndexSizeError:")
    );
    // Negative sizes flip the rect (M240 pin flip: spec
    // getImageData steps adjust sx/sy by the negative size;
    // the M85 test pinned the old throw). (5,5,-2,-2) reads
    // the same 2x2 red block at (3,3).
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = x.getImageData(5, 5, -2, -2); \
             return d.width + 'x' + d.height + ':' + d.data[0] + ',' + d.data[3]; })()"
        ),
        "2x2:255,255"
    );
    // The returned data is a real Uint8ClampedArray.
    assert_eq!(
        eval_str(&mut rt, "x.getImageData(0, 0, 1, 1).data.constructor.name"),
        "Uint8ClampedArray"
    );
}

#[test]
fn to_data_url_png() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(&mut rt, "x.fillStyle = 'red'; x.fillRect(0, 0, 10, 10);");
    let url = eval_str(&mut rt, "c.toDataURL()");
    assert!(
        url.starts_with("data:image/png;base64,iVBORw0KGgo"),
        "PNG magic in base64: {url:.60}"
    );
    assert!(url.len() > 100, "a 10x10 red PNG is not empty");
    // Undrawn canvas: still a valid (transparent) PNG.
    assert!(
        eval_str(
            &mut rt,
            "(() => { const b = document.createElement('canvas'); \
             return b.toDataURL(); })()"
        )
        .starts_with("data:image/png;base64,iVBORw0KGgo")
    );
    // A 0-size canvas has no PNG to encode.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const b = document.createElement('canvas'); \
             b.width = 0; b.height = 0; return b.toDataURL(); })()"
        ),
        "data:,"
    );
    // The type argument is ignored (Tier 1: PNG only).
    assert!(
        eval_str(&mut rt, "c.toDataURL('image/jpeg')")
            .starts_with("data:image/png;base64,")
    );
}

#[test]
fn canvases_are_independent() {
    let mut rt = new_rt();
    setup(&mut rt);
    eval(
        &mut rt,
        "var d = document.createElement('canvas'); d.width = 10; d.height = 10; \
         document.body.appendChild(d); var y = d.getContext('2d'); \
         x.fillStyle = 'red'; x.fillRect(0, 0, 10, 10);",
    );
    assert_eq!(pixel(&mut rt, 5, 5), "255,0,0,255");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const p = y.getImageData(5, 5, 1, 1).data; \
             return p[0] + ',' + p[3]; })()"
        ),
        "0,0"
    );
}
