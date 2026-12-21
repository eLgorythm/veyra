//! Minimal local test server for `tests/network.rs` and
//! `tests/resources.rs`.
//! Plain HTTP on `127.0.0.1:0`; routes: `/ok` (HTML), `/plain`
//! (text/plain), `/not-found` (404), `/search` (HTML echo of the
//! query — stands in for a search engine), plus the M8 resource
//! routes: `/style.css`, `/app.js`, `/img.png` (100×100 gradient
//! PNG), `/data.json`, `/page.html` (a page using all of them
//! plus a 404 stylesheet), `/page-fetch.html` (a page whose async
//! IIFE fetches `/data.json`). M65: `/echo-post` (JSON echo of
//! `{method, body, contentType}`) + `/page-post.html` (a page
//! whose async IIFE POSTs to it). M66: `/form-echo` (HTML echo
//! of the method + urlencoded pairs) + `/page-form.html` (a
//! POST form + a GET form). No live internet.

#![cfg(feature = "network")]

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

pub struct TestServer {
    pub port: u16,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl TestServer {
    pub fn start() -> Self {
        let (port_tx, port_rx) = std::sync::mpsc::channel::<u16>();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("test server runtime");
            rt.block_on(async move {
                let listener = TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind test server");
                let port = listener.local_addr().expect("local addr").port();
                port_tx.send(port).expect("send port");
                let mut shutdown_rx = shutdown_rx;
                loop {
                    tokio::select! {
                        _ = &mut shutdown_rx => break,
                        accept = listener.accept() => {
                            let Ok((stream, _)) = accept else { break };
                            tokio::spawn(async move {
                                let io = TokioIo::new(stream);
                                let _ = http1::Builder::new()
                                    .serve_connection(io, service_fn(handle))
                                    .await;
                            });
                        }
                    }
                }
            });
        });
        let port = port_rx.recv().expect("receive port");
        TestServer {
            port,
            shutdown: Some(shutdown_tx),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, path.trim_start_matches('/'))
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

/// M68: Digest verification for the auth fixtures — an
/// INDEPENDENT implementation (own header parser, own
/// response formula) so the server is a real verifier, not a
/// mirror of the engine's `digest_auth.rs`. The hash
/// PRIMITIVE is shared with the engine (same md-5/sha2
/// crates); the RFC-vector unit tests break the circularity
/// from the other side.
fn digest_params(header: &str) -> Option<Vec<(String, String)>> {
    let header = header.strip_prefix("Digest ")?;
    let mut parts: Vec<&str> = Vec::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (i, c) in header.char_indices() {
        match c {
            '\\' if in_quotes => escaped = !escaped,
            '"' if !escaped => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                parts.push(&header[start..i]);
                start = i + 1;
            }
            _ => escaped = false,
        }
    }
    parts.push(&header[start..]);
    let mut out = Vec::new();
    for part in parts {
        let part = part.trim();
        let eq = part.find('=')?;
        let name = part[..eq].trim().to_ascii_lowercase();
        let raw = part[eq + 1..].trim();
        let value = if let Some(stripped) = raw.strip_prefix('"') {
            let mut val = String::new();
            let mut esc = false;
            for c in stripped.chars() {
                if esc {
                    val.push(c);
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    break;
                } else {
                    val.push(c);
                }
            }
            val
        } else {
            raw.split(|c: char| c.is_whitespace() || c == ',')
                .next()
                .unwrap_or("")
                .to_string()
        };
        out.push((name, value));
    }
    Some(out)
}

fn digest_hex(algorithm: &str, data: &[u8]) -> Option<String> {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    match algorithm {
        "MD5" => {
            use md5::Digest;
            Some(hex(&md5::Md5::digest(data)))
        }
        "SHA-256" => {
            use sha2::Digest;
            Some(hex(&sha2::Sha256::digest(data)))
        }
        _ => None,
    }
}

/// Verify a Digest `Authorization` against the challenge this
/// route issued: the header's `nonce` must be the expected one,
/// username `user`, realm `Veyra`, and the `response` must
/// recompute from the known password `pass` (the qop=auth
/// formula when the header carries `qop=auth`, the RFC 2617
/// no-qop formula otherwise).
fn digest_ok(req: &Request<Incoming>, expected_nonce: &str, algorithm: &str) -> bool {
    let auth = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let Some(params) = digest_params(auth) else {
        return false;
    };
    let get = |n: &str| {
        params
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
    };
    if get("username") != Some("user") || get("nonce") != Some(expected_nonce) {
        return false;
    }
    let realm = get("realm").unwrap_or("");
    if realm != "Veyra" {
        return false;
    }
    let uri = match req.uri().query() {
        Some(q) => format!("{}?{q}", req.uri().path()),
        None => req.uri().path().to_string(),
    };
    let method = req.method().to_string();
    let Some(ha1) = digest_hex(algorithm, format!("user:{realm}:pass").as_bytes()) else {
        return false;
    };
    let Some(ha2) = digest_hex(algorithm, format!("{method}:{uri}").as_bytes()) else {
        return false;
    };
    let expected = if get("qop") == Some("auth") {
        let nc = get("nc").unwrap_or("00000001");
        let cnonce = get("cnonce").unwrap_or("");
        digest_hex(
            algorithm,
            format!("{ha1}:{expected_nonce}:{nc}:{cnonce}:auth:{ha2}").as_bytes(),
        )
    } else {
        digest_hex(
            algorithm,
            format!("{ha1}:{expected_nonce}:{ha2}").as_bytes(),
        )
    };
    expected.is_some_and(|e| get("response") == Some(e.as_str()))
}

/// A 401 with a Digest challenge (M68 fixture helper).
fn digest_401(challenge: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(401)
        .header("content-type", "text/html")
        .header("www-authenticate", challenge)
        .body(Full::new(Bytes::from(
            "<html><head><title>Denied</title></head><body><p>DIGEST-MARKER</p></body></html>",
        )))
        .unwrap()
}

async fn handle(req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = req.uri().path().to_string();
    let (status, content_type, body) = match path.as_str() {
        "/ok" => (
            200,
            "text/html; charset=utf-8",
            "<html><head><title>Local OK</title></head><body><p>hi</p></body></html>"
                .to_string(),
        ),
        "/plain" => (200, "text/plain", "just text".to_string()),
        "/not-found" => (404, "text/html", "nope".to_string()),
        // M39: /redir is built below (302 + Location header);
        // /final is its target.
        "/final" => (
            200,
            "text/html; charset=utf-8",
            "<html><head><title>Redirect target</title></head><body><p>final</p></body></html>"
                .to_string(),
        ),
        "/search" => (
            200,
            "text/html",
            format!(
                "<title>Search: {}</title>",
                req.uri().query().unwrap_or("")
            ),
        ),
        // M8 resource routes.
        "/style.css" => (
            200,
            "text/css",
            "#box{background-color:rgb(0,0,255);width:20px;height:20px}div{font-size:16px}"
                .to_string(),
        ),
        // M94: a second external sheet for the tab-A retention
        // test (multitab.rs): a distinct URL + rule so tab B's
        // sheet is distinguishable from tab A's in the
        // per-context memo.
        "/style-b.css" => (
            200,
            "text/css",
            "#box{width:40px;height:40px}".to_string(),
        ),
        "/app.js" => (
            200,
            "text/javascript",
            "document.getElementById('t').textContent='external';".to_string(),
        ),
        "/data.json" => (
            200,
            "application/json",
            "{\"msg\":\"fetched\"}".to_string(),
        ),
        "/page.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Resource page</title><link rel=\"stylesheet\" href=\"/style.css\"><link rel=\"stylesheet\" href=\"/missing.css\"><script src=\"/app.js\"></script></head><body style=\"margin:0\"><div id=\"t\">inline</div><div id=\"box\"></div><img src=\"/img.png\" style=\"display:block;width:100px;height:100px\"></body></html>"
                .to_string(),
        ),
        "/page-fetch.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Fetch page</title></head><body style=\"margin:0\"><div id=\"t\">none</div><script>fetch('/data.json').then(function(r){return r.text();}).then(function(t){document.getElementById('t').textContent=t;});</script></body></html>"
                .to_string(),
        ),
        // M54: image-state page — a good 100×100 PNG, a 404
        // image, an `<img>` with no `src`, and one whose `src`
        // is set by script AFTER load (to a URL never fetched:
        // `/img.png?late=1` — deliberately NOT the good img's
        // URL, so the per-URL map lookup must miss).
        "/page-img.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Image page</title></head><body style=\"margin:0\"><p id=\"para\">Para One</p><p id=\"hidden\" style=\"display:none\">Hidden</p><img id=\"good\" src=\"/img.png\"><img id=\"broken\" src=\"/missing.png\"><img id=\"nosrc\"><img id=\"late\"><script>document.getElementById('late').src = '/img.png?late=1';</script></body></html>"
                .to_string(),
        ),
        // M56: <img> vs <input type=image> parity page — same
        // 100x100 src, good and broken, side by side.
        "/page-image-input.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Image input page</title></head><body style=\"margin:0\"><img id=\"img\" src=\"/img.png\"><input id=\"inp\" type=\"image\" src=\"/img.png\"><img id=\"imgbroken\" src=\"/missing.png\"><input id=\"inpbroken\" type=\"image\" src=\"/missing.png\"></body></html>"
                .to_string(),
        ),
        // M57: history pages — same script on both, parameterized
        // by marker. The `popstate` listener records the event
        // state twice: into `window.__pop` (this document only —
        // the fresh-`TabJs` rebuild resets it) and appended to
        // `localStorage['pop-log']` (survives traversals, so a
        // two-step traversal's two events are visible in order).
        // M102: the `hashchange` listener records `oldURL->newURL`
        // into `localStorage['hash-log']` the same way (traversals
        // reload the document, so only localStorage survives).
        "/hist-a" => (
            200,
            "text/html; charset=utf-8",
            hist_page("A"),
        ),
        "/hist-b" => (
            200,
            "text/html; charset=utf-8",
            hist_page("B"),
        ),
        // M10 module routes.
        "/mod-b.js" => (200, "text/javascript", "export const x = 41;".to_string()),
        "/mod-entry.js" => (
            200,
            "text/javascript",
            "import { x } from './mod-b.js'; document.getElementById('t').textContent = 'entry' + x;"
                .to_string(),
        ),
        "/mod-wrong-mime.js" => (200, "text/html", "export const x = 1;".to_string()),
        "/mod-page.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Module page</title><script type=\"module\" src=\"/mod-entry.js\"></script></head><body style=\"margin:0\"><div id=\"t\">none</div><script type=\"module\">import { x } from './mod-b.js'; document.getElementById('t').textContent += '|inline' + x;</script></body></html>"
                .to_string(),
        ),
        // M89: external-defer fixture — `/defer.js` writes the
        // defer marker; `/page-defer.html` is an inline script
        // (runs first) + an external defer script in <head>.
        "/defer.js" => (
            200,
            "text/javascript",
            "document.getElementById('t').textContent += 'defer';".to_string(),
        ),
        "/page-defer.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Defer page</title><script defer src=\"/defer.js\"></script></head><body style=\"margin:0\"><div id=\"t\"></div><script>document.getElementById('t').textContent += 'inline,';</script></body></html>"
                .to_string(),
        ),
        // M42: a page whose stylesheet + script are
        // cookie-personalized (see /personal.css + /personal.js
        // below): the same URL serves different bytes per
        // context, so the sheet/script memos must be keyed by
        // (context, URL).
        "/page-personal" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Personal page</title><link rel=\"stylesheet\" href=\"/personal.css\"><script src=\"/personal.js\"></script></head><body style=\"margin:0\"><div id=\"t\">none</div></body></html>"
                .to_string(),
        ),
        // M64: a page whose script is behind Basic auth.
        "/page-auth.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Auth page</title><script src=\"/basic-js\"></script></head><body style=\"margin:0\"><div id=\"t\">none</div></body></html>"
                .to_string(),
        ),
        // M68: a page whose script + image are behind Digest auth.
        "/page-digest.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Digest page</title><script src=\"/digest-js\"></script></head><body style=\"margin:0\"><div id=\"t\">none</div><img id=\"img\" src=\"/digest-img\"></body></html>"
                .to_string(),
        ),
        // M65: a page whose async IIFE POSTs a string body to
        // `/echo-post` and writes the echo JSON into #t.
        "/page-post.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Post page</title></head><body style=\"margin:0\"><div id=\"t\">none</div><script>fetch('/echo-post', { method: 'POST', body: 'hello=world' }).then(function(r){return r.text();}).then(function(t){document.getElementById('t').textContent=t;});</script></body></html>"
                .to_string(),
        ),
        // M66: the form fixture — a POST form (text / hidden /
        // checkbox / radio / single + multi select / textarea /
        // submit / reset) and a GET form. Defaults are
        // non-empty so the reset step can assert restoration.
        "/page-form.html" => (
            200,
            "text/html; charset=utf-8",
            "<!DOCTYPE html><html><head><title>Form page</title></head><body style=\"margin:0\"><form id=\"fpost\" action=\"/form-echo\" method=\"post\"><input type=\"text\" id=\"q\" name=\"q\" value=\"default-q\"><input type=\"hidden\" id=\"hid\" name=\"hid\" value=\"secret\"><input type=\"checkbox\" id=\"agree\" name=\"agree\" value=\"yes\" checked><input type=\"radio\" id=\"r-red\" name=\"color\" value=\"red\"><input type=\"radio\" id=\"r-blue\" name=\"color\" value=\"blue\"><select id=\"pick\" name=\"pick\"><option value=\"a\">A</option><option value=\"b\" selected>B</option><option value=\"c\">C</option></select><select id=\"multi\" name=\"multi\" multiple><option value=\"m1\">M1</option><option value=\"m2\">M2</option><option value=\"m3\">M3</option></select><textarea id=\"bio\" name=\"bio\">hello</textarea><input type=\"submit\" id=\"go\" name=\"send\" value=\"Go\"><input type=\"reset\" id=\"rst\" value=\"Reset\"></form><form id=\"fget\" action=\"/form-echo\" method=\"get\"><input type=\"text\" id=\"gq\" name=\"gq\" value=\"\"><input type=\"submit\" id=\"ggo\" value=\"Search\"></form></body></html>"
                .to_string(),
        ),
        _ => (404, "text/html", "unknown route".to_string()),
    };
    // M42: cookie-partition routes — the response depends on
    // the request's Cookie header or query, so they are built
    // here (the route table has no header column).
    let cookie = req
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("(none)")
        .to_string();
    if path == "/set" {
        let c = req
            .uri()
            .query()
            .and_then(|q| q.strip_prefix("c="))
            .unwrap_or("?");
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/html")
            .header("set-cookie", format!("session={c}; Path=/"))
            .body(Full::new(Bytes::from(format!("set {c}"))))
            .unwrap());
    }
    if path == "/echo" {
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/plain")
            .body(Full::new(Bytes::from(cookie)))
            .unwrap());
    }
    if path == "/personal.css" {
        // Red for session=A, blue for session=B, green for no
        // session — the memo test reads the computed color.
        let body = if cookie.contains("session=A") {
            "#t{color:rgb(255, 0, 0)}"
        } else if cookie.contains("session=B") {
            "#t{color:rgb(0, 0, 255)}"
        } else {
            "#t{color:rgb(0, 128, 0)}"
        };
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/css")
            .header("cache-control", "max-age=60")
            .body(Full::new(Bytes::from(body)))
            .unwrap());
    }
    if path == "/personal.js" {
        let body = if cookie.contains("session=A") {
            "window.__from = 'A';"
        } else if cookie.contains("session=B") {
            "window.__from = 'B';"
        } else {
            "window.__from = 'none';"
        };
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/javascript")
            .header("cache-control", "max-age=60")
            .body(Full::new(Bytes::from(body)))
            .unwrap());
    }
    // /img.png is binary: the 100×100 gradient PNG fixture
    // (same bytes as the CLI bench fixture), base64-embedded.
    if path == "/img.png" {
        let png = veyra_engine_api::decode_base64(PNG_100_B64)
            .expect("test PNG fixture decodes");
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "image/png")
            .body(Full::new(Bytes::from(png)))
            .unwrap());
    }
    // M39: /redir 302s to /final (the route table has no header
    // column, so the redirect is built here).
    if path == "/redir" {
        return Ok(Response::builder()
            .status(302)
            .header("location", "/final")
            .header("content-type", "text/html")
            .body(Full::new(Bytes::new()))
            .unwrap());
    }
    // M64: Basic-auth routes — the response depends on the
    // request's `Authorization` header, so they are built here
    // (the route table has no header column). `/basic` is the
    // document fixture (401 + `WWW-Authenticate: Basic
    // realm="Veyra"` unless `Authorization: Basic
    // dXNlcjpwYXNz` — `user:pass` — is present, then 200 +
    // marker); `/basic-digest` always 401s with a Digest-only
    // challenge (Tier 2: the engine must never attempt Basic
    // against it); `/basic-js` is the subresource fixture (a
    // script behind the same Basic gate).
    let authorized = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let basic_ok = authorized == "Basic dXNlcjpwYXNz";
    if path == "/basic" {
        if basic_ok {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/html; charset=utf-8")
                .body(Full::new(Bytes::from(
                    "<html><head><title>Secret</title></head><body><p>SECRET-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        return Ok(Response::builder()
            .status(401)
            .header("content-type", "text/html")
            .header("www-authenticate", "Basic realm=\"Veyra\"")
            .body(Full::new(Bytes::from(
                "<html><head><title>Denied</title></head><body><p>UNAUTHORIZED-MARKER</p></body></html>",
            )))
            .unwrap());
    }
    if path == "/basic-digest" {
        // M68: real MD5 (no-qop) verifier — the challenge is
        // the same minimal RFC 2617 shape as before.
        if digest_ok(&req, "abc123", "MD5") {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/html; charset=utf-8")
                .body(Full::new(Bytes::from(
                    "<html><head><title>DigestSecret</title></head><body><p>DIGEST-SECRET-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        return Ok(digest_401("Digest realm=\"Veyra\", nonce=\"abc123\""));
    }
    // M68: SHA-256 + qop=auth verifier.
    if path == "/digest-sha256" {
        if digest_ok(&req, "sha256nonce", "SHA-256") {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/html; charset=utf-8")
                .body(Full::new(Bytes::from(
                    "<html><head><title>DigestSha256</title></head><body><p>DIGEST-SHA256-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        return Ok(digest_401(
            "Digest realm=\"Veyra\", nonce=\"sha256nonce\", algorithm=SHA-256, qop=\"auth\", opaque=\"sha256opaque\"",
        ));
    }
    // M68: stale flow — stateless: a correct response for
    // nonce N1 earns a 401 with `stale=true` + nonce N2; a
    // correct response for N2 earns the 200. The engine test
    // asserts the 200 + exactly one Auth pause, which proves
    // the second fetch was engine-internal.
    if path == "/digest-stale" {
        if digest_ok(&req, "stale-nonce-2", "MD5") {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/html; charset=utf-8")
                .body(Full::new(Bytes::from(
                    "<html><head><title>DigestStale</title></head><body><p>DIGEST-STALE-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        if digest_ok(&req, "stale-nonce-1", "MD5") {
            return Ok(digest_401(
                "Digest realm=\"Veyra\", nonce=\"stale-nonce-2\", stale=true",
            ));
        }
        return Ok(digest_401("Digest realm=\"Veyra\", nonce=\"stale-nonce-1\""));
    }
    // M68: mixed Basic+Digest — accepts Digest ONLY (a Basic
    // attempt earns a 401), so a 200 proves the engine
    // preferred Digest over Basic.
    if path == "/digest-mixed" {
        if digest_ok(&req, "mixednonce", "MD5") {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/html; charset=utf-8")
                .body(Full::new(Bytes::from(
                    "<html><head><title>DigestMixed</title></head><body><p>DIGEST-MIXED-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        return Ok(Response::builder()
            .status(401)
            .header("content-type", "text/html")
            .header("www-authenticate", "Basic realm=\"Veyra\"")
            .header("www-authenticate", "Digest realm=\"Veyra\", nonce=\"mixednonce\"")
            .body(Full::new(Bytes::from(
                "<html><head><title>Denied</title></head><body><p>DIGEST-MARKER</p></body></html>",
            )))
            .unwrap());
    }
    // M68: subresource fixtures behind Digest (MD5 no-qop).
    if path == "/digest-js" {
        if digest_ok(&req, "subnonce", "MD5") {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/javascript")
                .body(Full::new(Bytes::from(
                    "document.getElementById('t').textContent='authed';",
                )))
                .unwrap());
        }
        return Ok(Response::builder()
            .status(401)
            .header("content-type", "text/javascript")
            .header("www-authenticate", "Digest realm=\"Veyra\", nonce=\"subnonce\"")
            .body(Full::new(Bytes::from("nope")))
            .unwrap());
    }
    if path == "/digest-img" {
        if digest_ok(&req, "subnonce", "MD5") {
            let png = veyra_engine_api::decode_base64(PNG_100_B64)
                .expect("test PNG fixture decodes");
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "image/png")
                .body(Full::new(Bytes::from(png)))
                .unwrap());
        }
        return Ok(Response::builder()
            .status(401)
            .header("content-type", "image/png")
            .header("www-authenticate", "Digest realm=\"Veyra\", nonce=\"subnonce\"")
            .body(Full::new(Bytes::from("nope")))
            .unwrap());
    }
    // M68: Basic-gated echo — answers with an HTML page
    // echoing the method + raw body (for the §2.3 POST-retry
    // engine test: the retried request must still be a POST
    // carrying the form body).
    if path == "/auth-echo" {
        if !basic_ok {
            return Ok(Response::builder()
                .status(401)
                .header("content-type", "text/html")
                .header("www-authenticate", "Basic realm=\"Veyra\"")
                .body(Full::new(Bytes::from(
                    "<html><head><title>Denied</title></head><body><p>UNAUTHORIZED-MARKER</p></body></html>",
                )))
                .unwrap());
        }
        use http_body_util::BodyExt;
        let method = req.method().to_string();
        let body_bytes = BodyExt::collect(req.into_body())
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let raw = String::from_utf8_lossy(&body_bytes).into_owned();
        let body = format!(
            "<!DOCTYPE html><html><head><title>AuthEcho</title></head><body style=\"margin:0\"><div id=\"t\">method={method}\n{raw}</div></body></html>"
        );
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/html")
            .body(Full::new(Bytes::from(body)))
            .unwrap());
    }
    if path == "/basic-js" {
        if basic_ok {
            return Ok(Response::builder()
                .status(200)
                .header("content-type", "text/javascript")
                .body(Full::new(Bytes::from(
                    "document.getElementById('t').textContent='authed';",
                )))
                .unwrap());
        }
        return Ok(Response::builder()
            .status(401)
            .header("content-type", "text/javascript")
            .header("www-authenticate", "Basic realm=\"Veyra\"")
            .body(Full::new(Bytes::from("nope")))
            .unwrap());
    }
    // M65: POST echo — answers every method with a JSON echo of
    // `{method, body, contentType}`. Named `/echo-post` (not
    // `/echo`) because `/echo` is already the M42 cookie echo
    // and its behaviour must not change.
    if path == "/echo-post" {
        use http_body_util::BodyExt;
        let method = req.method().to_string();
        let content_type = req
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body_bytes = BodyExt::collect(req.into_body())
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let body = String::from_utf8_lossy(&body_bytes).into_owned();
        let echo = serde_json::json!({
            "method": method,
            "body": body,
            "contentType": content_type,
        })
        .to_string();
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(echo)))
            .unwrap());
    }
    // M66: form echo — answers every method with an HTML page
    // echoing the method plus the received urlencoded pairs
    // (query for GET, body for POST), one `k=v` per line in
    // `#t`. Values are url-decoded so gates assert real values.
    if path == "/form-echo" {
        use http_body_util::BodyExt;
        let method = req.method().to_string();
        let query = req.uri().query().unwrap_or("").to_string();
        let body_bytes = BodyExt::collect(req.into_body())
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let raw = if method == "GET" {
            query
        } else {
            String::from_utf8_lossy(&body_bytes).into_owned()
        };
        let mut lines = vec![format!("method={method}")];
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            lines.push(format!("{}={}", url_decode(k), url_decode(v)));
        }
        let body = format!(
            "<!DOCTYPE html><html><head><title>Echo</title></head><body style=\"margin:0\"><div id=\"t\">{}</div></body></html>",
            lines.join("\n")
        );
        return Ok(Response::builder()
            .status(200)
            .header("content-type", "text/html")
            .body(Full::new(Bytes::from(body)))
            .unwrap());
    }
    Ok(Response::builder()
        .status(status)
        .header("content-type", content_type)
        .body(Full::new(Bytes::from(body)))
        .unwrap())
}

/// M66: `application/x-www-form-urlencoded` decoding — `+` is a
/// space, `%XX` is the byte. Invalid sequences pass through
/// unchanged (the echo is a test fixture, not a parser).
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                };
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push(hi * 16 + lo);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// M57 history fixture page. `marker` is `A` or `B`.
fn hist_page(marker: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><title>Hist {marker}</title></head><body>\
        <div id=\"m\">{marker}</div><script>\
        window.__pop = [];\
        window.addEventListener('popstate', function(e) {{\
          window.__pop.push(JSON.stringify(e.state));\
          var log = localStorage.getItem('pop-log') || '';\
          localStorage.setItem('pop-log', log + JSON.stringify(e.state) + ';');\
        }});\
        window.addEventListener('hashchange', function(e) {{\
          var log = localStorage.getItem('hash-log') || '';\
          localStorage.setItem('hash-log', log + e.oldURL + '->' + e.newURL + ';');\
        }});\
        </script></body></html>"
    )
}

/// 100×100 gradient PNG (R=x*255/100, G=y*255/100, B=128), the
/// same fixture as the CLI bench. Generated once with the `image`
/// crate; embedded as base64 so the test needs no fixture file.

pub(crate) const PNG_100_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAGQAAABkCAYAAABw4pVUAAAC3ElEQVR4Ae3AA6AkWZbG8f937o3IzKdyS2Oubdu2bdu2bdu2bWmMnpZKr54yMyLu+Xa3anqmhztr1a/CZzuAAgRQgAAKEEABAihAAQIoQAAFCKAAARSgAAEUIIACBFCAAAoQQAEKEEABAihAAAUIoAAFCKAAARQggAIEUIAAClCAAAoQQAECKEAABShAAAUIoAABFCCAAgRQgAIEUIAAChBAAQIoQAECKEAABQigAAEUIIACFCCAAgRQgAAKEEABKsFV/3NQKVz1PweV4Kr/OagUrvqfg0pw1f8cVApX/c9BJbjqfw4qhav+56ASXPU/B5XCVf9zUClc9T8HleCq/zmoFK76n4NKcNX/HFQKV/3PQSW46n8OKoWr/uegElz1PweVwlX/c1ApXPU/B5Xgqv85qBSu+p+DSnDV/xxUClf9z0EluOp/DiqFq/7noBJc9T8HlcJV/3NQCa76n4NK4ar/OagUrvqfg0pw1f8cVApX/c9BJbjqfw4qhav+56ASXPU/B5XCVf9zUAmu+p+DSuGq/zmoFK76n4NKcNX/HFQKV/3PQSW46n8OKoWr/uegElz1PweVwlX/c1AJrvqfg0rhqv85qARX/c9BpXDV/xxUClf9z0EluOp/DiqFq/7noBJc9T8HlcJV/3NQCa76n4NK4ar/OagEV/3PQaVw1f8cVApX/c9BJbjqfw4qhav+56ASXPU/B5XCVf9zUAmu+p+DSuGq/zmoBFf9z0GlcNX/HFSCq/7noFK46n8OKoWr/uegElz1PweVwlX/c1AJrvqfg0rhqv85qARX/c9BpXDV/xxUgqv+56BSuOp/DiqFq/7noBJc9T8HlcJV/3NQCa76n4NK4ar/OagEV/3PQaVw1f8cVIKr/uegUrjqfw4qwVX/c1ApXPU/B5XCVf9zUAmu+p+DSuGq/zmoBFf9z0GlcNX/HFSCq/7noFK46n8OKsFV/3NQKVz1Pwf/CAc2BQiE66qwAAAAAElFTkSuQmCC";
