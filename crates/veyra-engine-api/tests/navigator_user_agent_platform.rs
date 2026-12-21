//! Engine-level `navigator.userAgent` / `navigator.platform` tests (M134):
//! the exact wire UA string, the host-derived platform, the
//! unchanged `maxTouchPoints` surface, getter-only accessors, and
//! no spoofed Chrome/Mozilla tokens. No live internet is used.

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

const PAGE: &str = "<!DOCTYPE html><html><body></body></html>";

/// The ONE shared identity: `navigator.userAgent` is byte-identical
/// to the string the engine sends on the wire (`NetConfig::default()`).
const EXPECTED_UA: &str = "Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)";

#[test]
fn user_agent_is_the_wire_string() {
    let mut engine = engine_with(PAGE);
    assert_eq!(eval_str(&mut engine, "navigator.userAgent"), EXPECTED_UA);
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn platform_is_linux_x86_64_on_this_host() {
    // The engine derives this from `std::env::consts::{OS, ARCH}`;
    // this host is Linux x86_64. The cfg gate keeps the exact pin
    // honest on other targets (the shape test below covers them).
    let mut engine = engine_with(PAGE);
    assert_eq!(eval_str(&mut engine, "navigator.platform"), "Linux x86_64");
}

#[test]
fn platform_shape_has_no_spoof() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "typeof navigator.platform === 'string' \
         && navigator.platform.length > 0 \
         && !navigator.platform.includes('Chrome') \
         && !navigator.platform.includes('Mozilla') \
         && !navigator.platform.includes('AppleWebKit')"
    ));
}

#[test]
fn max_touch_points_still_zero() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "navigator.maxTouchPoints === 0"
    ));
}

#[test]
fn user_agent_getter_only_no_setter() {
    // Read-only, pinned via the property descriptor (mode-independent):
    // a getter exists, no setter does.
    let mut engine = engine_with(PAGE);
    // (`var`, not `const`: each step is a separate evaluate in the
    // same realm, and Boa rejects a duplicate lexical declaration
    // across evaluates — the M133 §5.1 trap.)
    assert!(eval_bool(
        &mut engine,
        "var d = Object.getOwnPropertyDescriptor(navigator, 'userAgent'); \
         typeof d.get === 'function' && d.set === undefined"
    ));
    assert!(eval_bool(
        &mut engine,
        "var d = Object.getOwnPropertyDescriptor(navigator, 'platform'); \
         typeof d.get === 'function' && d.set === undefined"
    ));
}

#[test]
fn user_agent_no_chrome_mozilla() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "navigator.userAgent.startsWith('Veyra/') \
         && !navigator.userAgent.includes('Chrome') \
         && !navigator.userAgent.includes('Mozilla')"
    ));
}

/// M139: `navigator.userAgentData` low-entropy values —
/// truth-first (M134): one Veyra brand, not mobile, the host
/// platform. A fresh object per access.
#[test]
fn user_agent_data_low_entropy_values() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "navigator.userAgentData.brands.length === 1 \
         && navigator.userAgentData.brands[0].brand === 'Veyra' \
         && navigator.userAgentData.brands[0].version === '0' \
         && navigator.userAgentData.mobile === false \
         && navigator.userAgentData.platform === 'Linux'"
    ));
    assert!(eval_bool(
        &mut engine,
        "navigator.userAgentData !== navigator.userAgentData"
    ));
}

/// M139: `getHighEntropyValues` resolves with the requested
/// known hints; an unknown hint is ignored (no key appears).
#[test]
fn user_agent_data_high_entropy_values() {
    let mut engine = engine_with(PAGE);
    let got = engine
        .evaluate_js_awaited(
            "navigator.userAgentData.getHighEntropyValues(['platform', 'architecture', 'uaFullVersion', 'bitness', 'platformVersion', 'model']).then(v => JSON.stringify(v))",
            None,
        )
        .unwrap();
    let JsValue::String(s) = got else {
        panic!("expected a string, got {got:?}");
    };
    assert!(s.contains("\"platform\":\"Linux\""), "json: {s}");
    assert!(s.contains("\"architecture\":\"x86\""), "json: {s}");
    assert!(s.contains("\"uaFullVersion\":\"0.1\""), "json: {s}");
    assert!(s.contains("\"bitness\":\"64\""), "json: {s}");
    assert!(s.contains("\"platformVersion\":\"\""), "json: {s}");
    assert!(s.contains("\"model\":\"\""), "json: {s}");
    let unknown = engine
        .evaluate_js_awaited(
            "navigator.userAgentData.getHighEntropyValues(['nope']).then(v => JSON.stringify(v))",
            None,
        )
        .unwrap();
    let JsValue::String(u) = unknown else {
        panic!("expected a string, got {unknown:?}");
    };
    assert!(!u.contains("nope"), "unknown hint must be ignored: {u}");
}

/// M139: `getHighEntropyValues` requires its hints argument
/// (WebIDL) — 0 args and a non-array both throw TypeError.
#[test]
fn user_agent_data_get_high_entropy_values_requires_hints() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { try { navigator.userAgentData.getHighEntropyValues(); return 'no-throw'; } catch (e) { return e.name; } })()"
        ),
        "TypeError"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { try { navigator.userAgentData.getHighEntropyValues(42); return 'no-throw'; } catch (e) { return e.name; } })()"
        ),
        "TypeError"
    );
}
