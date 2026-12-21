//! M83: `URLSearchParams` / `Blob` / `FormData` /
//! `AbortController` / `FileReader` Tier 1 unit tests. Shape:
//! the harness helpers of `xhr.rs` (`BoaRuntime::new(&doc)`
//! + `set_fetch_hook` + `drain_jobs`); the echo hook returns
//! the request body so the tests here exercise the JS APIs
//! and the body wiring, not the wire.

#![cfg(feature = "js")]

use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, CredentialsMode, FetchHook, FetchResult, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";
const DOC_URL: &str = "http://example.com/page.html";

fn new_rt() -> BoaRuntime {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(DOC_URL.to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_document_url(DOC_URL.to_string());
    rt
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "fc_test").expect("eval succeeds")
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

/// `typeof` for all five APIs (M71 checklist flip) plus
/// `ArrayBuffer` (§0.1 — Boa ships it, the audit note was
/// wrong) and `URL.createObjectURL` / `revokeObjectURL`
/// (absent until M198, present since).
#[test]
fn fetch_companions_present() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            "[
                typeof URLSearchParams,
                typeof Blob,
                typeof FormData,
                typeof AbortController,
                typeof AbortSignal,
                typeof FileReader,
                typeof ArrayBuffer,
                typeof URL.createObjectURL,
                typeof URL.revokeObjectURL,
            ].join('|')"
        ),
        "function|function|function|function|function|function|function|function|function"
    );
}

/// `URLSearchParams`: parse, serialize, `+`, get/getAll, set,
/// delete, sort, iteration, `size`, percent-decoding.
#[test]
fn url_search_params_basics() {
    let mut rt = new_rt();
    let out = eval_str(
        &mut rt,
        r#"
        (() => {
            const p = new URLSearchParams('a=1&b=2&b=3&c=x+y&d=%41%42&e=%');
            const out = [];
            out.push(p.toString());
            out.push(p.get('b'));
            out.push(p.getAll('b').join(','));
            out.push(p.get('c'));
            out.push(p.get('d'));
            out.push(p.get('e'));
            out.push(p.has('a'));
            p.set('a', '9');
            p.delete('b');
            p.append('z', 'a b&c=d');
            out.push(p.toString());
            p.sort();
            out.push(p.toString());
            out.push(p.size);
            const keys = [...p.keys()].join(',');
            const entries = [...p.entries()].map(([k, v]) => k + '=' + v).join(';');
            out.push(keys);
            out.push(entries);
            const q = new URLSearchParams('?x=1');
            out.push(q.toString());
            const r = new URLSearchParams([['k', 'v'], ['k2', 'v2']]);
            out.push(r.toString());
            const s = new URLSearchParams({ m: 'n' });
            out.push(s.toString());
            const t = new URLSearchParams(new URLSearchParams('u=v'));
            out.push(t.toString());
            return out.join('\n');
        })()
        "#,
    );
    let expected = [
        "a=1&b=2&b=3&c=x+y&d=AB&e=%25",
        "2",
        "2,3",
        "x y",
        "AB",
        "%",
        "true",
        "a=9&c=x+y&d=AB&e=%25&z=a+b%26c%3Dd",
        "a=9&c=x+y&d=AB&e=%25&z=a+b%26c%3Dd",
        "5",
        "a,c,d,e,z",
        "a=9;c=x y;d=AB;e=%;z=a b&c=d",
        "x=1",
        "k=v&k2=v2",
        "m=n",
        "u=v",
    ]
    .join("\n");
    assert_eq!(out, expected);
}

/// `URL.searchParams` is live: mutating the params updates
/// `href`, and setting `search` refreshes the params.
#[test]
fn url_search_params_live() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                const u = new URL('https://example.com/p?a=1&b=2');
                const out = [];
                u.searchParams.append('c', '3');
                out.push(u.href);
                u.searchParams.set('a', '9');
                out.push(u.href);
                u.search = '?x=1';
                out.push(u.searchParams.toString());
                out.push(u.searchParams.get('a'));
                const same = u.searchParams === u.searchParams;
                out.push(same);
                return out.join('|');
            })()
            "#
        ),
        "https://example.com/p?a=1&b=2&c=3|https://example.com/p?a=9&b=2&c=3|x=1||true"
    );
}

/// `Blob`: parts, size, type (lowercased + sanitized),
/// slice (clamped, never throws), empty blob, stringified
/// non-string parts.
#[test]
fn blob_basics() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                const b = new Blob(['hello', ' ', new Blob(['world']), '!'], { type: 'TEXT/Plain' });
                const out = [];
                out.push(b.size);
                out.push(b.type);
                const s = b.slice(0, 5);
                out.push(s.size);
                const empty = b.slice(99, 200);
                out.push(empty.size);
                const neg = b.slice(-5);
                out.push(neg.size);
                const t = b.slice(2, 2);
                out.push(t.size);
                const bad = new Blob(['x'], { type: 'text/html; charset=utf-8' });
                out.push(bad.type);
                const empty2 = new Blob();
                out.push(empty2.size);
                const num = new Blob([42, true, null, undefined]);
                out.push(num.size);
                return out.join('|');
            })()
            "#
        ),
        "12|text/plain|5|0|5|0|text/html; charset=utf-8|0|19"
    );
}

/// `Blob.text()` / `arrayBuffer()` resolve asynchronously
/// (never synchronously — the promise resolves on the job
/// queue).
#[test]
fn blob_async_methods() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
        const b = new Blob(['héllo']);
        let text = null, buf = null;
        b.text().then(t => { text = t; });
        b.arrayBuffer().then(a => { buf = new Uint8Array(a).length; });
        "#,
    );
    // `Array.prototype.join` renders `null` as `""`.
    assert_eq!(eval_str(&mut rt, "[text, buf].join('|')"), "|");
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "[text, buf].join('|')"), "héllo|6");
}

/// `FormData`: append/set/get/getAll/has/delete, iteration,
/// blob values, duplicate names. (`Blob` has no `name` in
/// the spec — the filename lives in the multipart encoder,
/// asserted by the fetch test below.)
#[test]
fn form_data_basics() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                const fd = new FormData();
                fd.append('a', '1');
                fd.append('a', '2');
                fd.set('a', '3');
                fd.append('b', new Blob(['data'], { type: 'text/plain' }), 'file.txt');
                fd.append('c', new Blob(['x']));
                const out = [];
                out.push(fd.get('a'));
                out.push(fd.getAll('a').join(','));
                out.push(fd.get('b') instanceof Blob);
                out.push(fd.get('b').size);
                out.push(fd.get('c').size);
                out.push(fd.has('b'));
                fd.delete('a');
                out.push(fd.has('a'));
                const keys = [...fd.keys()].join(',');
                out.push(keys);
                const entries = [...fd.entries()].map(([k, v]) => k + '=' + (v instanceof Blob ? 'BLOB' : v)).join(';');
                out.push(entries);
                return out.join('|');
            })()
            "#
        ),
        "3|3|true|4|1|true|false|b,c|b=BLOB;c=BLOB"
    );
}

/// `FormData` constructor: wrong types throw `TypeError`.
#[test]
fn form_data_ctor_errors() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                const out = [];
                const t = (f) => { try { f(); out.push('no-throw'); } catch (e) { out.push(e.name + ': ' + e.message); } };
                t(() => new FormData({}));
                t(() => new FormData(document.createElement('div')));
                t(() => new FormData(document.createElement('form'), {}));
                t(() => new FormData(document.createElement('form'), document.createElement('div')));
                return out.join('\n');
            })()
            "#
        ),
        "TypeError: FormData constructor: first argument is not a form element\n\
         TypeError: FormData constructor: first argument is not a form element\n\
         TypeError: FormData constructor: submitter is not an element\n\
         TypeError: FormData constructor: submitter is not a submit button"
    );
}

/// `AbortController` / `AbortSignal`: `.signal` identity,
/// abort-once, `aborted` / `reason` / `throwIfAborted`,
/// `onabort` + listener, `dispatchEvent`.
#[test]
fn abort_controller_basics() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                const out = [];
                const c = new AbortController();
                out.push(c.signal === c.signal);
                out.push(c.signal.aborted);
                out.push(c.signal.reason.name);
                let fired = 0;
                c.signal.addEventListener('abort', () => { fired++; });
                c.signal.onabort = () => { fired += 10; };
                c.abort();
                out.push(c.signal.aborted);
                out.push(c.signal.reason.name);
                out.push(fired);
                c.abort();
                out.push(fired);
                let threw = null;
                try { c.signal.throwIfAborted(); } catch (e) { threw = e.name; }
                out.push(threw);
                const c2 = new AbortController();
                c2.abort(new Error('custom'));
                out.push(c2.signal.reason.message);
                let dispatched = c2.signal.dispatchEvent(new Event('abort'));
                out.push(dispatched);
                const c3 = new AbortController();
                let d = c3.signal.dispatchEvent(new Event('custom'));
                out.push(d);
                const s = c3.signal;
                out.push(s.aborted);
                return out.join('|');
            })()
            "#
        ),
        "true|false|AbortError|true|AbortError|11|11|AbortError|custom|true|true|false"
    );
}

/// `AbortSignal` cannot be constructed directly (spec —
/// abstract constructor).
#[test]
fn abort_signal_abstract_ctor() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            r#"
            (() => {
                try { new AbortSignal(); return 'no-throw'; }
                catch (e) { return e.name + ': ' + e.message; }
            })()
            "#
        ),
        "TypeError: Illegal constructor"
    );
}

/// `FileReader`: `readAsText` is LOADING immediately after the
/// call and DONE + `result` after the job drains; events fire
/// `loadstart` → `load` → `loadend` in order.
#[test]
fn file_reader_text_ordering() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
        const r = new FileReader();
        const events = [];
        r.onloadstart = () => events.push('loadstart');
        r.addEventListener('load', () => events.push('load'));
        r.onloadend = () => events.push('loadend');
        const b = new Blob(['hello world']);
        r.readAsText(b);
        "#,
    );
    // `join` renders `result: null` as `""`.
    assert_eq!(
        eval_str(&mut rt, "[r.readyState, r.result, events.join(',')].join('|')"),
        "1||"
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "[r.readyState, r.result, events.join(',')].join('|')"),
        "2|hello world|loadstart,load,loadend"
    );
}

/// `FileReader.readAsDataURL`: `data:` prefix + MIME + base64
/// round-trip; `readAsArrayBuffer` returns a real buffer.
#[test]
fn file_reader_data_url_and_buffer() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
        const r = new FileReader();
        const r2 = new FileReader();
        r.readAsDataURL(new Blob(['AB'], { type: 'text/plain' }));
        r2.readAsArrayBuffer(new Blob(['AB']));
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(
            &mut rt,
            "[r.result, r2.result ? new Uint8Array(r2.result).join(',') : null].join('|')"
        ),
        "data:text/plain;base64,QUI=|65,66"
    );
}

/// `FileReader.abort()` while LOADING leaves `result` null
/// and fires `abort` + `loadend` (no `load`).
#[test]
fn file_reader_abort() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
        const r = new FileReader();
        const events = [];
        r.addEventListener('load', () => events.push('load'));
        r.addEventListener('abort', () => events.push('abort'));
        r.addEventListener('loadend', () => events.push('loadend'));
        r.readAsText(new Blob(['x']));
        r.abort();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "[r.readyState, r.result, events.join(',')].join('|')"),
        "2||abort,loadend"
    );
}

/// Echo hook: the response body is `<content-type>|<body>`.
fn echo_hook() -> FetchHook {
    Rc::new(
        |_url: &str,
         _method: &str,
         headers: &[(String, String)],
         body: Option<&[u8]>,
         _credentials: CredentialsMode| {
            let ct = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let body_str = body
                .map(String::from_utf8_lossy)
                .unwrap_or_default()
                .to_string();
            Ok(FetchResult {
                status: 200,
                headers: vec![("Content-Type".to_string(), "text/plain".to_string())],
                body: format!("{ct}|{body_str}").into_bytes(),
                final_url: "http://example.com/echo".to_string(),
                redirected: false,
            })
        },
    )
}

/// `fetch()` with an already-aborted signal rejects with
/// `AbortError` immediately (the hook is never called — a
/// live signal would resolve instead).
#[test]
fn fetch_aborted_signal_rejects() {
    let mut rt = new_rt();
    rt.set_fetch_hook(echo_hook());
    eval(
        &mut rt,
        r#"
        const c = new AbortController();
        c.abort();
        let outcome = 'pending';
        fetch('http://example.com/', { signal: c.signal })
            .then(() => { outcome = 'resolved'; })
            .catch((e) => { outcome = 'rejected:' + e.name; });
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "outcome"), "rejected:AbortError");
}

/// `fetch()` body wiring: `URLSearchParams` → urlencoded +
/// default CT; `FormData` → multipart + boundary CT;
/// `Blob` → bytes + blob CT; caller CT wins.
#[test]
fn fetch_body_types() {
    let mut rt = new_rt();
    rt.set_fetch_hook(echo_hook());
    rt.eval_awaited(
        r#"
        const results = [];
        const p = new URLSearchParams('a=1&b=x y');
        fetch('http://example.com/echo', { method: 'POST', body: p })
            .then((r) => r.text()).then((t) => results.push(t));
        const fd = new FormData();
        fd.append('name', 'El');
        fd.append('file', new Blob(['hello'], { type: 'text/plain' }), 'a.txt');
        fetch('http://example.com/echo', { method: 'POST', body: fd })
            .then((r) => r.text()).then((t) => results.push(t));
        fetch('http://example.com/echo', {
            method: 'POST',
            body: new Blob(['raw'], { type: 'text/csv' }),
            headers: { 'Content-Type': 'application/custom' },
        }).then((r) => r.text()).then((t) => results.push(t));
        fetch('http://example.com/echo', {
            method: 'POST',
            body: new Blob(['raw2']),
        }).then((r) => r.text()).then((t) => results.push(t));
        "#,
        "fc_test",
        None,
    )
    .expect("eval_awaited succeeds");
    let out = eval_str(&mut rt, "results.join('\\n---\\n')");
    let parts: Vec<&str> = out.split("\n---\n").collect();
    assert_eq!(parts.len(), 4, "got: {out}");
    assert_eq!(parts[0], "application/x-www-form-urlencoded|a=1&b=x+y");
    assert!(
        parts[1].starts_with("multipart/form-data; boundary=----VeyraFormBoundary"),
        "got: {}",
        parts[1]
    );
    assert!(parts[1].contains("Content-Disposition: form-data; name=\"name\""));
    assert!(parts[1].contains("Content-Disposition: form-data; name=\"file\"; filename=\"a.txt\""));
    assert!(parts[1].contains("Content-Type: text/plain"));
    assert!(parts[1].contains("hello\r\n--"), "got: {}", parts[1]);
    assert_eq!(parts[2], "application/custom|raw");
    assert_eq!(parts[3], "|raw2");
}

/// `XMLHttpRequest.send()` accepts the same body set; a
/// `responseType: "blob"` response is a `Blob`; an
/// `arraybuffer` response is a real `ArrayBuffer`.
#[test]
fn xhr_body_and_response_types() {
    let mut rt = new_rt();
    rt.set_fetch_hook(echo_hook());
    eval(
        &mut rt,
        r#"
        const out = [];
        const x1 = new XMLHttpRequest();
        x1.open('POST', 'http://example.com/echo');
        x1.responseType = 'blob';
        x1.onload = () => {
            out.push('blob:' + x1.response.type + ':' + x1.response.size);
            x1.response.text().then((t) => out.push('text:' + t));
        };
        x1.send(new URLSearchParams('a=1'));
        const x2 = new XMLHttpRequest();
        x2.open('POST', 'http://example.com/echo');
        x2.responseType = 'arraybuffer';
        x2.onload = () => {
            const u = new Uint8Array(x2.response);
            out.push('buf:' + u.join(','));
        };
        x2.send(new FormData());
        "#,
    );
    rt.drain_jobs();
    let out = eval_str(&mut rt, "out.join('|')");
    // The echo body itself contains `|` (the `ct|body`
    // separator), so split-based matching breaks the `text:`
    // entry — `contains` for all three.
    assert!(out.contains("blob:text/plain:"), "got: {out}");
    assert!(
        out.contains("text:application/x-www-form-urlencoded|a=1"),
        "got: {out}"
    );
    assert!(out.contains("buf:"), "got: {out}");
}
