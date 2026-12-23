//! M202 area C: preload session scope (H14), keepalive
//! unload delivery (H9), sandbox vacuum (H2), unpredictable
//! tab ids (H12).

#![cfg(feature = "js")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use veyra_engine_api::{Config, Engine, InitScriptOwner, JsValue};

const HTML: &str = "<!DOCTYPE html><html><head><title>t</title></head><body></body></html>";

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

#[test]
fn preload_contexts_none_scoped_to_owner_session() {
    let mut engine = Engine::new(Config::default());
    let blank = engine.browser().active_tab().id;
    engine.add_init_script(
        "window.__ownerA = 1;".to_string(),
        None,
        true,
        None,
        InitScriptOwner::Session("sess-a".to_string()),
    );
    // A tab created by session B (claimed for B) never runs
    // A's session-global preload.
    let b_tab = engine.browser_mut().new_tab_in_context("default");
    engine.claim_tab_for_session(b_tab, "sess-b");
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "String(window.__ownerA)"), "undefined");
    // The blank tab was claimed by A at registration: runs.
    assert!(engine.browser_mut().switch_to_tab(blank));
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "String(window.__ownerA)"), "1");
    // Prune A (disconnect): script gone, claim released, so
    // B's session-global preload can now claim the blank tab.
    assert_eq!(engine.remove_init_scripts_of_session("sess-a"), 1);
    engine.add_init_script(
        "window.__ownerB = 2;".to_string(),
        None,
        true,
        None,
        InitScriptOwner::Session("sess-b".to_string()),
    );
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "String(window.__ownerA)"), "undefined");
    assert_eq!(eval_str(&mut engine, "String(window.__ownerB)"), "2");
}

#[test]
fn keepalive_fetch_in_pagehide_is_delivered_before_next_load() {
    // Local recording server.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = received.clone();
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(false).ok();
        if let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .ok();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n")
                            && String::from_utf8_lossy(&buf).contains("keepalive-ping")
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            sink.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf).into_owned());
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
        }
    });

    let mut engine = Engine::new(Config::default());
    let url = format!("http://127.0.0.1:{port}/");
    let html = format!(
        "<!DOCTYPE html><html><body><script>\
         addEventListener('pagehide', () => {{\
           fetch('/collect', {{ method: 'POST', keepalive: true, body: 'keepalive-ping' }});\
         }});\
         </script></body></html>"
    );
    engine.load_html(&url, &html);
    // Navigating away fires pagehide; the keepalive request
    // must already be delivered when the next load returns
    // (synchronous send — the unload delivery guarantee).
    engine.load_html(&url, HTML);
    server.join().expect("server thread");
    let got = received.lock().unwrap();
    assert_eq!(got.len(), 1, "exactly one keepalive request: {got:?}");
    assert!(got[0].contains("POST /collect"), "request line: {}", got[0]);
    assert!(got[0].contains("keepalive-ping"), "body: {}", got[0]);
}

#[test]
fn keepalive_body_over_quota_rejects() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://127.0.0.1:9/", HTML);
    let settled = engine.evaluate_js_awaited(
        "fetch('/x', { method: 'POST', keepalive: true, body: 'x'.repeat(64*1024+1) })\
         .then(() => 'ok', (e) => 'rejected:' + e.name)",
        None,
    );
    assert_eq!(
        settled.expect("awaited evaluate"),
        JsValue::String("rejected:TypeError".to_string())
    );
}

#[test]
fn sandbox_popups_modals_downloads_are_vacuum() {
    // H2 residual verification, M214 update: window.open
    // exists now (popup tab + allow-popups enforced at the
    // frame drain). M234 update: alert / confirm / prompt
    // exist as auto-dismiss dialogs (no dialog UI to block
    // on; sandbox modal suppression is vacuous).
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", HTML);
    assert_eq!(
        eval_str(
            &mut engine,
            "[typeof window.open, typeof alert, typeof confirm, typeof prompt].join(',')"
        ),
        "function,function,function,function"
    );
}

#[test]
fn tab_ids_are_unpredictable_and_distinct() {
    let mut engine = Engine::new(Config::default());
    let a = engine.browser().active_tab().id;
    let b = engine.browser_mut().new_tab_in_context("default");
    assert_ne!(a, 1);
    assert_ne!(a, b);
    assert!(a >= (1 << 38) && a < (1 << 40), "tab partition: {a}");
    assert!(b >= (1 << 38) && b < (1 << 40), "tab partition: {b}");
}
