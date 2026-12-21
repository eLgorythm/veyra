//! M84: `crypto.getRandomValues` / `crypto.randomUUID` /
//! `crypto.subtle.digest` unit tests. Shape: the harness
//! helpers of `xhr.rs` / `fetch_companions.rs`
//! (`BoaRuntime::new(&doc)` + `drain_jobs`); the secure
//! runtime uses a loopback URL (secure per §0.2), the
//! non-secure runtime uses `about:blank`. Pure-Rust helper
//! tests (`is_secure_context`, `format_uuid_v4`) live in
//! `crypto_bindings.rs` itself (M83 precedent).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";
/// Loopback = secure context (§0.2).
const SECURE_URL: &str = "http://127.0.0.1:8080/page.html";

fn new_rt_url(url: &str) -> BoaRuntime {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(url.to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_document_url(url.to_string());
    rt
}

fn new_rt() -> BoaRuntime {
    new_rt_url(SECURE_URL)
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "crypto_test").expect("eval succeeds")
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

/// `` `${e.name}: ${e.message}` `` for a throwing
/// expression (M82 lesson — assert the name, not just the
/// message).
fn eval_throws(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(
        rt,
        &format!(
            "(() => {{ try {{ {expr}; return 'no-throw'; }} catch (e) {{ return e.name + ': ' + e.message; }} }})()"
        ),
    )
}

/// Presence/shape on a secure context (gate group 1).
#[test]
fn crypto_present_secure() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            "[\n                typeof crypto,\n                typeof crypto.getRandomValues,\n                typeof crypto.randomUUID,\n                typeof crypto.subtle,\n                typeof crypto.subtle.digest,\n                typeof crypto.subtle.generateKey,\n            ].join('|')"
        ),
        "object|function|function|object|function|undefined"
    );
    assert!(eval_throws(&mut rt, "new crypto()").starts_with("TypeError:"));
}

/// `getRandomValues`: all 9 integer types filled, same
/// object returned, two calls differ, length preserved,
/// empty array ok.
#[test]
fn get_random_values_fill() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        r#"
        (() => {
            const kinds = [
                new Int8Array(8), new Uint8Array(8),
                new Uint8ClampedArray(8),
                new Int16Array(4), new Uint16Array(4),
                new Int32Array(2), new Uint32Array(2),
                new BigInt64Array(1), new BigUint64Array(1),
            ];
            for (const a of kinds) {
                if (crypto.getRandomValues(a) !== a) return false;
                if (a.length !== (a.BYTES_PER_ELEMENT === 8 ? 1 : a.BYTES_PER_ELEMENT === 4 ? 2 : a.BYTES_PER_ELEMENT === 2 ? 4 : 8)) return false;
            }
            // Two fills of the same array differ (randomness,
            // not a constant fill).
            const a = new Uint8Array(32);
            crypto.getRandomValues(a);
            const first = [...a].join(',');
            crypto.getRandomValues(a);
            if ([...a].join(',') === first) return false;
            // BigInt elements are real BigInts.
            const b = new BigUint64Array(2);
            crypto.getRandomValues(b);
            if (typeof b[0] !== 'bigint') return false;
            // Empty array is a no-op that still returns itself.
            const e = new Uint8Array(0);
            if (crypto.getRandomValues(e) !== e) return false;
            return true;
        })()
        "#
    ));
}

/// `getRandomValues` errors: quota, float types, `DataView`,
/// non-object.
#[test]
fn get_random_values_errors() {
    let mut rt = new_rt();
    // 65536 bytes is the quota boundary — allowed.
    assert!(eval_bool(
        &mut rt,
        "crypto.getRandomValues(new Uint8Array(65536)) instanceof Uint8Array"
    ));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues(new Uint8Array(65537))")
        .starts_with("QuotaExceededError:"));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues(new Float32Array(2))")
        .starts_with("TypeMismatchError:"));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues(new Float64Array(2))")
        .starts_with("TypeMismatchError:"));
    assert!(eval_throws(
        &mut rt,
        "crypto.getRandomValues(new DataView(new ArrayBuffer(8)))"
    )
    .starts_with("TypeMismatchError:"));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues(42)").starts_with("TypeError:"));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues('x')").starts_with("TypeError:"));
    assert!(eval_throws(&mut rt, "crypto.getRandomValues({})").starts_with("TypeMismatchError:"));
}

/// `randomUUID`: v4 shape, lowercase, 100 unique values.
#[test]
fn random_uuid_format() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        r#"
        (() => {
            const re = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
            const seen = new Set();
            for (let i = 0; i < 100; i++) {
                const u = crypto.randomUUID();
                if (!re.test(u)) return false;
                if (u !== u.toLowerCase()) return false;
                seen.add(u);
            }
            return seen.size === 100;
        })()
        "#
    ));
}

const HEX_HELPER: &str = r#"
const hex = (buf) => [...new Uint8Array(buf)].map(b => b.toString(16).padStart(2, '0')).join('');
"#;

/// `subtle.digest`: known vectors, object form, inputs,
/// promise shape; unknown algorithm rejects.
#[test]
fn digest_vectors() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        &format!(
            "{HEX_HELPER}\n            let r256 = null, r1 = null, r384 = null, r512 = null, rObj = null, rEmpty = null, rErr = null;\n            const abc = new Uint8Array([97, 98, 99]);\n            crypto.subtle.digest('SHA-256', abc).then(b => {{ r256 = hex(b); }});\n            crypto.subtle.digest('SHA-1', abc).then(b => {{ r1 = hex(b); }});\n            crypto.subtle.digest('SHA-384', abc).then(b => {{ r384 = hex(b); }});\n            crypto.subtle.digest('SHA-512', abc).then(b => {{ r512 = hex(b); }});\n            crypto.subtle.digest({{ name: 'SHA-256' }}, abc).then(b => {{ rObj = hex(b); }});\n            crypto.subtle.digest('SHA-256', new Uint8Array(0)).then(b => {{ rEmpty = hex(b); }});\n            crypto.subtle.digest('MD5', abc).catch(e => {{ rErr = e.name + ': ' + e.message; }});\n            "
        ),
    );
    // Nothing settled before the drain (deferred delivery).
    assert_eq!(
        eval_str(&mut rt, "[r256, r1, r384, r512, rObj, rEmpty, rErr].join('|')"),
        "||||||"
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "r256"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        eval_str(&mut rt, "r1"),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        eval_str(&mut rt, "r384"),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
    assert_eq!(
        eval_str(&mut rt, "r512"),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
    assert_eq!(eval_str(&mut rt, "rObj"), eval_str(&mut rt, "r256"));
    assert_eq!(
        eval_str(&mut rt, "rEmpty"),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert!(eval_str(&mut rt, "rErr").starts_with("NotSupportedError:"));
}

/// `subtle.digest`: `ArrayBuffer` / `Uint8Array` /
/// `DataView` inputs agree, and the result is a
/// `Promise<ArrayBuffer>` with the right `byteLength`.
#[test]
fn digest_inputs_and_promise_shape() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        &format!(
            "{HEX_HELPER}\n            let hBuf = null, hView = null, hTyped = null, isPromise = false, byteLen = -1;\n            const abc = new Uint8Array([97, 98, 99]);\n            const p = crypto.subtle.digest('SHA-256', abc.buffer);\n            isPromise = p instanceof Promise;\n            p.then(b => {{ hBuf = hex(b); byteLen = b.byteLength; }});\n            crypto.subtle.digest('SHA-256', abc).then(b => {{ hTyped = hex(b); }});\n            crypto.subtle.digest('SHA-256', new DataView(abc.buffer)).then(b => {{ hView = hex(b); }});\n            "
        ),
    );
    rt.drain_jobs();
    assert!(eval_bool(&mut rt, "isPromise"));
    assert_eq!(eval_num(&mut rt, "byteLen"), 32.0);
    let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(eval_str(&mut rt, "hBuf"), want);
    assert_eq!(eval_str(&mut rt, "hTyped"), want);
    assert_eq!(eval_str(&mut rt, "hView"), want);
}

/// `digest` with a non-BufferSource rejects `TypeError`.
#[test]
fn digest_non_buffer_source_rejects() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "let rErr = null;\n            crypto.subtle.digest('SHA-256', 'abc').catch(e => { rErr = e.name + ': ' + e.message; });",
    );
    rt.drain_jobs();
    assert!(eval_str(&mut rt, "rErr").starts_with("TypeError:"));
}

/// Non-secure context (plain http, non-loopback): `subtle`
/// and `randomUUID` are `undefined`, `getRandomValues`
/// works. M203 A200-M9: `about:blank` is no longer the
/// non-secure pin — it is a secure context under the ONE
/// definition (see `about_blank_is_secure_m203`).
#[test]
fn non_secure_context() {
    let mut rt = new_rt_url("http://example.com/page.html");
    assert_eq!(
        eval_str(
            &mut rt,
            "[typeof crypto, typeof crypto.subtle, typeof crypto.randomUUID, typeof crypto.getRandomValues].join('|')"
        ),
        "object|undefined|undefined|function"
    );
    assert!(eval_bool(
        &mut rt,
        "crypto.getRandomValues(new Uint8Array(4)) instanceof Uint8Array"
    ));
    assert!(eval_throws(&mut rt, "crypto.randomUUID()").starts_with("TypeError:"));
}

/// M203 A200-M9: one secure-context definition —
/// `about:blank` reports `isSecureContext === true` AND
/// exposes `crypto.subtle` (before M203 the two definitions
/// disagreed: true vs absent).
#[test]
fn about_blank_is_secure_m203() {
    let mut rt = new_rt_url("about:blank");
    assert_eq!(
        eval_str(
            &mut rt,
            "[window.isSecureContext, typeof crypto.subtle, typeof crypto.randomUUID].join('|')"
        ),
        "true|object|function"
    );
    let mut rt = new_rt_url("http://example.com/");
    assert_eq!(
        eval_str(
            &mut rt,
            "[window.isSecureContext, typeof crypto.subtle].join('|')"
        ),
        "false|undefined"
    );
}
