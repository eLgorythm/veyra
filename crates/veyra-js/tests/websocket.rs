//! `WebSocket` (M82) unit tests — binding behaviour only (no
//! network): constructor validation, accessors, `send()` /
//! `close()` state errors, listener plumbing. The live round-trip
//! (echo, close handshake, binary delivery, protocol negotiation) is
//! covered by the `veyra-net` tests and the CDP / BiDi gates.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";
// M201 H10: loopback document origin — a public origin
// (example.com) opening ws://127.0.0.1 is Private Network
// Access and now correctly blocked; these constructor
// tests are about binding shape, not PNA.
const DOC_URL: &str = "http://127.0.0.1/page.html";

fn new_rt() -> BoaRuntime {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(DOC_URL.to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_document_url(DOC_URL.to_string());
    rt
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match rt.eval(expr, "ws_test") {
        Ok(JsValue::Bool(b)) => b,
        Ok(other) => panic!("{expr} is not a bool: {other:?}"),
        Err(e) => panic!("{expr} threw: {e}"),
    }
}

#[test]
fn websocket_present_and_shape() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "typeof WebSocket === 'function'"));
    assert!(eval_bool(
        &mut rt,
        "typeof WebSocket.prototype.send === 'function'"
    ));
    assert!(eval_bool(
        &mut rt,
        "typeof WebSocket.prototype.close === 'function'"
    ));
    assert!(eval_bool(
        &mut rt,
        "typeof WebSocket.prototype.addEventListener === 'function'"
    ));
    assert!(eval_bool(
        &mut rt,
        "typeof WebSocket.prototype.removeEventListener === 'function'"
    ));
    assert!(eval_bool(
        &mut rt,
        "typeof WebSocket.prototype.dispatchEvent === 'function'"
    ));
    // ReadyState constants — constructor and prototype spellings.
    assert!(eval_bool(&mut rt, "WebSocket.CONNECTING === 0"));
    assert!(eval_bool(&mut rt, "WebSocket.OPEN === 1"));
    assert!(eval_bool(&mut rt, "WebSocket.CLOSING === 2"));
    assert!(eval_bool(&mut rt, "WebSocket.CLOSED === 3"));
    assert!(eval_bool(
        &mut rt,
        "new WebSocket('ws://127.0.0.1:1/').CONNECTING === 0"
    ));
    assert!(eval_bool(
        &mut rt,
        "new WebSocket('ws://127.0.0.1:1/').OPEN === 1"
    ));
    assert!(eval_bool(
        &mut rt,
        "new WebSocket('ws://127.0.0.1:1/').CLOSING === 2"
    ));
    assert!(eval_bool(
        &mut rt,
        "new WebSocket('ws://127.0.0.1:1/').CLOSED === 3"
    ));
    // M120: `MessageEvent` IS a constructor now — the worker
    // `postMessage` API needs it (the page-side `onmessage`
    // handler receives a `MessageEvent`, and the worker
    // scope constructs one). The M82 expectation that it is
    // absent was correct then and is wrong now (M112
    // precedent: the test, not the engine, is corrected).
    // M235: `CloseEvent` is a constructor now (event batch).
    assert!(eval_bool(&mut rt, "typeof MessageEvent === 'function'"));
    assert!(eval_bool(
        &mut rt,
        "new MessageEvent('message', {data: 'x'}).data === 'x'"
    ));
    assert!(eval_bool(&mut rt, "typeof CloseEvent === 'function'"));
    assert!(eval_bool(
        &mut rt,
        "new CloseEvent('close', {code: 1000}).code === 1000"
    ));
    // M234: `alert` exists as an auto-dismiss dialog
    // (no dialog UI; confirm -> false, prompt -> null).
    assert!(eval_bool(&mut rt, "typeof alert === 'function'"));
    assert!(eval_bool(&mut rt, "confirm('x') === false"));
    assert!(eval_bool(&mut rt, "prompt('x') === null"));
}

#[test]
fn constructor_returns_connecting_immediately() {
    let mut rt = new_rt();
    // No server listens on port 1: the handshake fails, but the
    // constructor returns at once with CONNECTING — it never
    // blocks waiting for the network.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.readyState === 0"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.url === 'ws://127.0.0.1:1/'"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.protocol === ''"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.extensions === ''"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.bufferedAmount === 0"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.binaryType === 'blob'"
    ));
}

#[test]
fn constructor_url_validation() {
    let mut rt = new_rt();
    // Non-ws(s) scheme → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('http://example.com/'); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('https://example.com/'); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // Unparseable URL → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('://bad'); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // Missing URL → TypeError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket(); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
    // A relative URL resolves against the document URL — here to
    // `http://…`, which is not ws/wss → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('/echo'); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // The URL attribute has no fragment (the fragment is dropped
    // at parse time).
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:9/x#frag'); ws.url === 'ws://127.0.0.1:9/x'"
    ));
}

#[test]
fn constructor_protocol_validation() {
    let mut rt = new_rt();
    // A single string protocol is accepted.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/', 'chat'); ws.readyState === 0"
    ));
    // An array of protocols is accepted.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/', ['chat', 'superchat']); ws.readyState === 0"
    ));
    // A duplicate protocol → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/', ['chat', 'chat']); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // An invalid token (space) → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/', ['bad proto']); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // A non-string, non-array protocols value → TypeError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/', 42); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
}

#[test]
fn send_requires_open_string() {
    let mut rt = new_rt();
    // Not open yet → InvalidStateError (the CONNECTING socket
    // has not completed its handshake).
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/').send('hi'); } catch (e) { t = (e instanceof DOMException) + ':' + e.name; } t === 'true:InvalidStateError'"
    ));
    // A non-string body → TypeError (Tier 1 is string-only).
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/').send(42); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { new WebSocket('ws://127.0.0.1:1/').send(); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
}

#[test]
fn close_code_validation() {
    let mut rt = new_rt();
    // Bad codes → InvalidAccessError; the socket stays CONNECTING.
    assert!(eval_bool(
        &mut rt,
        "var t = null; var ws = new WebSocket('ws://127.0.0.1:1/'); try { ws.close(1005); } catch (e) { t = (e instanceof DOMException) + ':' + e.name; } t === 'true:InvalidAccessError' && ws.readyState === 0"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; var ws = new WebSocket('ws://127.0.0.1:1/'); try { ws.close(2999); } catch (e) { t = (e instanceof DOMException) + ':' + e.name; } t === 'true:InvalidAccessError' && ws.readyState === 0"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; var ws = new WebSocket('ws://127.0.0.1:1/'); try { ws.close(5000); } catch (e) { t = (e instanceof DOMException) + ':' + e.name; } t === 'true:InvalidAccessError' && ws.readyState === 0"
    ));
    // Reason over 123 UTF-8 bytes → SyntaxError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; var ws = new WebSocket('ws://127.0.0.1:1/'); try { ws.close(1000, 'x'.repeat(124)); } catch (e) { t = e.name; } t === 'SyntaxError'"
    ));
    // A valid close while CONNECTING moves the state to CLOSING
    // (and the thread never fires `open` for it).
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.close(1000, 'done'); ws.readyState === 2"
    ));
    // `close()` twice: the second is a no-op in CLOSING.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.close(); ws.close(1000); ws.readyState === 2"
    ));
}

#[test]
fn binary_type_setter() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.binaryType = 'arraybuffer'; ws.binaryType === 'arraybuffer'"
    ));
    assert!(eval_bool(
        &mut rt,
        // M178: WebIDL enum assignment IGNORES an invalid value
        // (spec) — M82 threw TypeError; no gate pinned the throw.
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.binaryType = 'text'; ws.binaryType === 'blob'"
    ));
}

#[test]
fn on_handlers_and_listeners() {
    let mut rt = new_rt();
    // `on*` starts null, takes a function, clears on null.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.onopen === null && ws.onmessage === null && ws.onerror === null && ws.onclose === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); var f = function(){}; ws.onopen = f; ws.onopen === f"
    ));
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.onopen = function(){}; ws.onopen = null; ws.onopen === null"
    ));
    // A non-function `on*` assignment clears the handler.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.onopen = function(){}; ws.onopen = 42; ws.onopen === null"
    ));
    // `addEventListener` with a non-function is ignored, not an
    // error.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.addEventListener('open', 42); true"
    ));
    // `dispatchEvent` on a fresh `Event` returns true (not
    // canceled) and runs the `onopen` handler with the WS as
    // `target` / `currentTarget`.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); var seen = null; ws.onopen = function(e) { seen = [e.type, e.target === ws, e.currentTarget === ws]; }; var r = ws.dispatchEvent(new Event('open')); r === true && seen[0] === 'open' && seen[1] === true && seen[2] === true"
    ));
    // `currentTarget` is null after the dispatch ends; `target`
    // stays set (spec).
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); var ev = new Event('open'); ws.dispatchEvent(ev); ev.currentTarget === null && ev.target === ws"
    ));
    // A cancelable event whose default is prevented makes
    // `dispatchEvent` return false.
    assert!(eval_bool(
        &mut rt,
        "var ws = new WebSocket('ws://127.0.0.1:1/'); ws.addEventListener('open', function(e) { e.preventDefault(); }); ws.dispatchEvent(new Event('open', {cancelable: true})) === false"
    ));
    // `dispatchEvent` with no argument → TypeError.
    assert!(eval_bool(
        &mut rt,
        "var t = null; var ws = new WebSocket('ws://127.0.0.1:1/'); try { ws.dispatchEvent(); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
}

#[test]
fn methods_reject_non_websocket_this() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { WebSocket.prototype.send.call({}, 'x'); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { WebSocket.prototype.close.call({}); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
    assert!(eval_bool(
        &mut rt,
        "var t = null; try { WebSocket.prototype.addEventListener.call({}, 'open', function(){}); } catch (e) { t = e.name; } t === 'TypeError'"
    ));
}
