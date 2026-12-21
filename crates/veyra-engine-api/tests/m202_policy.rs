//! M202 area A: CSP eval/style/form-action/UIR, SRI,
//! meta-CSP preload, Permissions-Policy delegation,
//! document.referrer + referrerpolicy, report-uri,
//! history policy, sandbox allow-forms/top-navigation.

#![cfg(all(feature = "js", feature = "network", feature = "resources"))]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_str(engine: &mut Engine, source: &str) -> String {
    match engine.evaluate_js(source) {
        Ok(JsValue::String(s)) => s,
        other => panic!("evaluate {source:?} -> {other:?}"),
    }
}

/// Tiny recording HTTP server: route -> (headers, body).
struct Server {
    port: u16,
    requests: Arc<Mutex<Vec<(String, String, String)>>>, // method, path, referer+body
}

impl Server {
    fn start(routes: HashMap<String, (Vec<(String, String)>, String)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let routes = routes.clone();
                let recorded = recorded.clone();
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    // Read headers, then body per content-length.
                    let mut header_end = None;
                    while header_end.is_none() {
                        match stream.read(&mut chunk) {
                            Ok(0) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                header_end = buf
                                    .windows(4)
                                    .position(|w| w == b"\r\n\r\n")
                                    .map(|p| p + 4);
                            }
                            Err(_) => return,
                        }
                    }
                    let header_end = header_end.unwrap();
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let content_length: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse().ok())
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_length {
                        match stream.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            Err(_) => break,
                        }
                    }
                    let body =
                        String::from_utf8_lossy(&buf[header_end..]).to_string();
                    let mut parts = head.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    let referer = head
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("referer:"))
                        .unwrap_or("")
                        .to_string();
                    recorded
                        .lock()
                        .unwrap()
                        .push((method, path.clone(), format!("{referer}|{body}")));
                    let bare = path.split('?').next().unwrap_or("/").to_string();
                    let (headers, resp_body) = routes
                        .get(&bare)
                        .cloned()
                        .unwrap_or_else(|| (vec![], "<title>nf</title>".to_string()));
                    let mut resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n",
                        resp_body.len()
                    );
                    let mut has_ct = false;
                    for (k, v) in &headers {
                        if k.eq_ignore_ascii_case("content-type") {
                            has_ct = true;
                        }
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    if !has_ct {
                        resp.push_str("content-type: text/html\r\n");
                    }
                    resp.push_str("\r\n");
                    resp.push_str(&resp_body);
                    let _ = stream.write_all(resp.as_bytes());
                });
            }
        });
        Server { port, requests }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }

    fn count(&self, path: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p, _)| p.split('?').next() == Some(path))
            .count()
    }

    fn bodies(&self, path: &str) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p, _)| p.split('?').next() == Some(path))
            .map(|(_, _, b)| b.clone())
            .collect()
    }
}

fn routes(
    entries: Vec<(&str, Vec<(&str, &str)>, &str)>,
) -> HashMap<String, (Vec<(String, String)>, String)> {
    entries
        .into_iter()
        .map(|(path, headers, body)| {
            (
                path.to_string(),
                (
                    headers
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    body.to_string(),
                ),
            )
        })
        .collect()
}

#[test]
fn meta_csp_style_elem_attr_nonce_and_cssom() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://example.test/",
        "<meta http-equiv=\"content-security-policy\" \
         content=\"style-src 'self' 'nonce-ok'; script-src 'unsafe-inline'\">\
         <style>#a{color:rgb(255,0,0)}</style>\
         <style nonce=\"ok\">#b{color:rgb(0,0,255)}</style>\
         <p id=\"a\">a</p><p id=\"b\">b</p>\
         <p id=\"c\" style=\"color:rgb(0,255,0)\">c</p>",
    );
    let color = |e: &mut Engine, id: &str| {
        eval_str(
            e,
            &format!(
                "getComputedStyle(document.getElementById('{id}')).getPropertyValue('color')"
            ),
        )
    };
    // <style> without nonce blocked; nonce style applies;
    // style= attribute blocked.
    assert_ne!(color(&mut engine, "a"), "#ff0000");
    assert_eq!(color(&mut engine, "b"), "#0000ff");
    assert_ne!(color(&mut engine, "c"), "#00ff00");
    // CSSOM write still applies (Chrome parity).
    eval_str(
        &mut engine,
        "document.getElementById('c').style.color='rgb(0,255,0)'; 'set'",
    );
    assert_eq!(color(&mut engine, "c"), "#00ff00");
}

#[test]
fn meta_csp_eval_blocked_automation_unaffected() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://example.test/",
        "<meta http-equiv=\"content-security-policy\" \
         content=\"script-src 'unsafe-inline'\">\
         <script>window.__r = 'not-run';\
         try { eval('window.__r = 1'); } catch (e) { window.__r = e.name; }</script>",
    );
    assert_eq!(eval_str(&mut engine, "window.__r"), "EvalError");
    // Automation evaluate is not page eval.
    assert_eq!(eval_str(&mut engine, "String(1+1)"), "2");
}

#[test]
fn sandbox_allow_forms_end_to_end() {
    let srv = Server::start(routes(vec![(
        "/form-target",
        vec![],
        "<title>landed</title>",
    )]));
    for (sandbox, expect_landed) in [
        ("allow-scripts", false),
        ("allow-scripts allow-forms", true),
    ] {
        let mut engine = Engine::new(Config::default());
        let action = srv.url("/form-target");
        engine.load_html(
            "http://example.test/",
            &format!(
                "<iframe sandbox=\"{sandbox}\" srcdoc=\"\
                 <form action='{action}'><input name='q' value='1'></form>\
                 <script>document.querySelector('form').submit();</script>\
                 \"></iframe>"
            ),
        );
        // Trigger a drain cycle.
        let _ = eval_str(&mut engine, "'tick'");
        let frames = engine.list_frames(engine.browser().active_tab().id);
        assert_eq!(frames.len(), 1);
        assert_eq!(
            frames[0].url.contains("/form-target"),
            expect_landed,
            "sandbox={sandbox} frame url={}",
            frames[0].url
        );
        // Top never navigates for a _self form.
        assert_eq!(engine.browser().active_tab().url, "http://example.test/");
    }
}

#[test]
fn sandbox_top_navigation_anchor() {
    let srv = Server::start(routes(vec![("/top", vec![], "<title>top</title>")]));
    for (sandbox, expect_top) in [
        ("allow-scripts", false),
        ("allow-scripts allow-top-navigation", true),
    ] {
        let mut engine = Engine::new(Config::default());
        let href = srv.url("/top");
        engine.load_html(
            &srv.url("/parent"),
            &format!(
                "<iframe sandbox=\"{sandbox}\" srcdoc=\"\
                 <a id='a' href='{href}' target='_top'>go</a>\
                 <script>document.getElementById('a').click();</script>\
                 \"></iframe>"
            ),
        );
        let _ = eval_str(&mut engine, "'tick'");
        assert_eq!(
            engine.browser().active_tab().url.contains("/top"),
            expect_top,
            "sandbox={sandbox} top={}",
            engine.browser().active_tab().url
        );
    }
}

#[test]
fn sri_script_and_link() {
    // sha256 of the bodies below, computed independently.
    // "window.__sri=1;" and "#s{color:rgb(255,0,0)}"
    let script_body = "window.__sri=1;";
    let css_body = "#s{color:rgb(255,0,0)}";
    let good_script = sri_sha256(script_body);
    let good_css = sri_sha256(css_body);
    let srv = Server::start(routes(vec![
        (
            "/app.js",
            vec![("content-type", "text/javascript")],
            script_body,
        ),
        ("/s.css", vec![("content-type", "text/css")], css_body),
        (
            "/good",
            vec![],
            &format!(
                "<script src='/app.js' integrity='{good_script}'></script>\
                 <link rel='stylesheet' href='/s.css' integrity='{good_css}'>\
                 <p id='s'>x</p>"
            ),
        ),
        (
            "/bad",
            vec![],
            "<script src='/app.js' integrity='sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='></script>\
             <link rel='stylesheet' href='/s.css' integrity='sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='>\
             <p id='s'>x</p>",
        ),
    ]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/good")).unwrap();
    assert_eq!(eval_str(&mut engine, "String(window.__sri)"), "1");
    assert_eq!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('s')).getPropertyValue('color')"
        ),
        "#ff0000"
    );
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/bad")).unwrap();
    assert_eq!(eval_str(&mut engine, "String(window.__sri)"), "undefined");
    assert_ne!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('s')).getPropertyValue('color')"
        ),
        "#ff0000"
    );
}

fn sri_sha256(body: &str) -> String {
    // Independent tiny SHA-256 via the same crate the engine
    // uses is circular; use known vectors instead.
    match body {
        "window.__sri=1;" => {
            "sha256-".to_string() + &sha256_b64_known(body)
        }
        "#s{color:rgb(255,0,0)}" => {
            "sha256-".to_string() + &sha256_b64_known(body)
        }
        _ => unreachable!(),
    }
}

fn sha256_b64_known(body: &str) -> String {
    // Filled from `printf %s "$body" | openssl dgst -sha256 -binary | base64`.
    match body {
        "window.__sri=1;" => "xfzJveFpEfu3JwQvyC3j3gAJNS0QcwWVbnm2zDaD6Cw=".to_string(),
        "#s{color:rgb(255,0,0)}" => "YnDdYJ6JCBxxTmjYWbik89om4RweeK4y46c1RnavzQU=".to_string(),
        _ => unreachable!(),
    }
}

#[test]
fn form_action_and_report_uri_and_meta_preload() {
    let srv = Server::start(routes(vec![
        (
            "/page",
            vec![(
                "content-security-policy",
                "form-action 'self'; img-src 'none'; report-uri /report",
            )],
            "<img src='/img.png'>\
             <form id='f' action='http://127.0.0.1:9/evil'></form>\
             <script>window.__x=1;</script>",
        ),
        ("/img.png", vec![("content-type", "image/png")], "png"),
        ("/report", vec![], "{}"),
        (
            "/meta",
            vec![],
            "<meta http-equiv='content-security-policy' content=\"img-src 'none'\">\
             <img src='/img2.png'>",
        ),
        ("/img2.png", vec![("content-type", "image/png")], "png"),
    ]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page")).unwrap();
    // img-src 'none': never fetched; violation reported.
    assert_eq!(srv.count("/img.png"), 0);
    assert!(srv.count("/report") >= 1, "report-uri POST sent");
    assert!(srv.bodies("/report")[0].contains("img-src"));
    // form-action 'self': cross-origin submit blocked.
    eval_str(&mut engine, "document.getElementById('f').submit(); 'sent'");
    assert!(engine.browser().active_tab().url.contains("/page"));
    // Meta CSP also gates the preload scanner.
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/meta")).unwrap();
    assert_eq!(srv.count("/img2.png"), 0);
}

#[test]
fn document_referrer_and_referrerpolicy_attr() {
    let srv = Server::start(routes(vec![
        (
            "/a",
            vec![],
            "<a id='x' href='/b'>b</a>\
             <a id='y' href='/c' referrerpolicy='no-referrer'>c</a>",
        ),
        ("/b", vec![], "<title>b</title>"),
        ("/c", vec![], "<title>c</title>"),
    ]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/a")).unwrap();
    assert_eq!(eval_str(&mut engine, "document.referrer"), "");
    eval_str(&mut engine, "document.getElementById('x').click(); 'go'");
    assert!(engine.browser().active_tab().url.contains("/b"));
    assert_eq!(
        eval_str(&mut engine, "document.referrer"),
        srv.url("/a")
    );
    engine.navigate(&srv.url("/a")).unwrap();
    eval_str(&mut engine, "document.getElementById('y').click(); 'go'");
    assert!(engine.browser().active_tab().url.contains("/c"));
    assert_eq!(eval_str(&mut engine, "document.referrer"), "");
    // Server saw no Referer for /c.
    let c_reqs = srv.bodies("/c");
    assert!(c_reqs.iter().all(|b| !b.contains("referer: http")));
}

#[test]
fn history_traversal_restores_policy() {
    let srv = Server::start(routes(vec![
        (
            "/csp",
            vec![("content-security-policy", "script-src 'unsafe-inline'")],
            "<script>window.__r='x';try{eval('1')}catch(e){window.__r=e.name}</script>",
        ),
        ("/plain", vec![], "<title>plain</title>"),
    ]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/csp")).unwrap();
    assert_eq!(eval_str(&mut engine, "window.__r"), "EvalError");
    engine.navigate(&srv.url("/plain")).unwrap();
    let tab_id = engine.browser().active_tab().id;
    // Back to the CSP entry (index 1: about:blank, /csp, /plain).
    engine
        .navigate_to_history_entry(tab_id, 1)
        .expect("traverse back");
    assert_eq!(eval_str(&mut engine, "window.__r"), "EvalError");
}

#[test]
fn permissions_policy_delegation_clipboard() {
    let srv = Server::start(routes(vec![(
        "/page",
        vec![("permissions-policy", "clipboard-write=()")],
        "<iframe id='f' allow='clipboard-write' \
         srcdoc='<p>kid</p>'></iframe>",
    )]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page")).unwrap();
    let frames = engine.list_frames(engine.browser().active_tab().id);
    assert_eq!(frames.len(), 1);
    // Parent policy denies clipboard-write for everyone; the
    // allow attribute cannot resurrect it in the frame.
    let out = engine.evaluate_in_frame(
        frames[0].frame_id, None,
        "navigator.clipboard.writeText('x').then(()=>'ok',e=>e.name)",
    );
    // Promise may not settle synchronously; accept either a
    // settled rejection name or check via a marker instead.
    let _ = out;
    let marker = engine.evaluate_in_frame(
        frames[0].frame_id, None,
        "window.__cb='pending';\
         navigator.clipboard.writeText('x').then(()=>{window.__cb='ok'},e=>{window.__cb='rej:'+e.name});\
         'started'",
    );
    assert!(marker.is_ok());
    engine.tick_js(std::time::Instant::now());
    let state = engine.evaluate_in_frame(frames[0].frame_id, None, "window.__cb");
    match state {
        Ok(JsValue::String(s)) => assert!(s.starts_with("rej:"), "got {s}"),
        other => panic!("frame clipboard state: {other:?}"),
    }
}

#[test]
fn upgrade_insecure_requests_subresource() {
    let srv = Server::start(routes(vec![
        (
            "/app.js",
            vec![("content-type", "text/javascript")],
            "window.__uir=1;",
        ),
        ("/plain", vec![], "<script src='/app.js'></script>"),
    ]));
    // UIR page built after server start (absolute http URL).
    let srv2 = Server::start(routes(vec![
        (
            "/app.js",
            vec![("content-type", "text/javascript")],
            "window.__uir=1;",
        ),
        (
            "/uir",
            vec![(
                "content-security-policy",
                "upgrade-insecure-requests",
            )],
            &format!("<script src='{}'></script>", srv.url("/app.js")),
        ),
    ]));
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/plain")).unwrap();
    assert_eq!(eval_str(&mut engine, "String(window.__uir)"), "1");
    // Upgraded to https against a plain-HTTP server: fails,
    // script does not run, and the http URL is not fetched.
    let before = srv.count("/app.js");
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv2.url("/uir")).unwrap();
    assert_eq!(eval_str(&mut engine, "String(window.__uir)"), "undefined");
    assert_eq!(srv.count("/app.js"), before);
}
