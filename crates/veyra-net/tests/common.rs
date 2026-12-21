//! Shared local test server for `veyra-net` integration tests.
//!
//! Plain HTTP on `127.0.0.1:0` (ephemeral port), one server per test,
//! driven by fixed routes. The server runs on its own tokio runtime
//! in a spawned thread; dropping the `TestServer` shuts it down.
//! No live internet is used by any test in this file.

#![cfg(feature = "network")]

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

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
    // Hit counts are read by `client.rs` tests; other binaries
    // that include this module (`cookies.rs`) never read them,
    // which would warn as dead code per-binary.
    #[allow(dead_code)]
    hits: Arc<Mutex<HashMap<String, usize>>>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl TestServer {
    pub fn start() -> Self {
        let (port_tx, port_rx) = std::sync::mpsc::channel::<u16>();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let hits = Arc::new(Mutex::new(HashMap::new()));
        let hits2 = hits.clone();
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
                            let hits = hits2.clone();
                            tokio::spawn(async move {
                                let io = TokioIo::new(stream);
                                let service = service_fn(move |req| {
                                    handle(req, hits.clone())
                                });
                                let _ = http1::Builder::new()
                                    .serve_connection(io, service)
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
            hits,
            shutdown: Some(shutdown_tx),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, path.trim_start_matches('/'))
    }

    // See the `hits` field: read by `client.rs` tests only.
    #[allow(dead_code)]
    pub fn hits(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap()
            .get(path)
            .copied()
            .unwrap_or(0)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

async fn handle(
    req: Request<Incoming>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = req.uri().path().to_string();
    *hits.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
    // M202: method+path counts for PNA preflight tests
    // (`hits("OPTIONS /pna-ok")`).
    let method_path = format!("{} {}", req.method().as_str(), path);
    *hits.lock().unwrap().entry(method_path).or_insert(0) += 1;
    let origin = req
        .headers()
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("*")
        .to_string();
    let is_pna_preflight = req.method().as_str() == "OPTIONS"
        && req
            .headers()
            .get("access-control-request-private-network")
            .is_some();
    let cookie = req
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("(none)")
        .to_string();
    let if_none_match = req
        .headers()
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let (status, headers, body): (u16, Vec<(String, String)>, Vec<u8>) = match path.as_str() {
        "/ok" => (
            200,
            vec![
                ("content-type".to_string(), "text/html; charset=utf-8".to_string()),
                ("cache-control".to_string(), "max-age=60".to_string()),
            ],
            b"<html><head><title>Local OK</title></head><body><p>hi</p></body></html>".to_vec(),
        ),
        "/css" => (
            200,
            vec![("content-type".to_string(), "text/css".to_string())],
            b"body { color: red; }".to_vec(),
        ),
        "/plain" => (
            200,
            vec![("content-type".to_string(), "text/plain".to_string())],
            b"just text".to_vec(),
        ),
        "/not-found" => (
            404,
            vec![("content-type".to_string(), "text/html".to_string())],
            b"nope".to_vec(),
        ),
        // M202 PNA: /pna-ok opts in (preflight gets
        // Allow-Private-Network + echoed Origin), /pna-deny
        // answers the preflight WITHOUT the opt-in header.
        "/pna-ok" if is_pna_preflight => (
            204,
            vec![
                ("access-control-allow-origin".to_string(), origin.clone()),
                (
                    "access-control-allow-private-network".to_string(),
                    "true".to_string(),
                ),
                ("access-control-max-age".to_string(), "600".to_string()),
            ],
            Vec::new(),
        ),
        "/pna-ok" => (
            200,
            vec![("content-type".to_string(), "text/plain".to_string())],
            b"pna ok".to_vec(),
        ),
        "/pna-deny" if is_pna_preflight => (
            204,
            vec![("access-control-allow-origin".to_string(), origin.clone())],
            Vec::new(),
        ),
        "/pna-deny" => (
            200,
            vec![("content-type".to_string(), "text/plain".to_string())],
            b"pna deny".to_vec(),
        ),
        // SameSite top-level tests fetch this from a public
        // initiator: opt in to PNA so the cookie decision is
        // what the test measures.
        "/echo-cookie" if is_pna_preflight => (
            204,
            vec![
                ("access-control-allow-origin".to_string(), origin.clone()),
                (
                    "access-control-allow-private-network".to_string(),
                    "true".to_string(),
                ),
                ("access-control-max-age".to_string(), "600".to_string()),
            ],
            Vec::new(),
        ),
        "/echo-cookie" => (
            200,
            vec![("content-type".to_string(), "text/plain".to_string())],
            cookie.into_bytes(),
        ),
        "/set-cookie" => (
            200,
            vec![
                ("content-type".to_string(), "text/plain".to_string()),
                ("set-cookie".to_string(), "sess=abc; Path=/".to_string()),
                ("set-cookie".to_string(), "pref=dark; Path=/; Max-Age=3600".to_string()),
            ],
            b"cookies set".to_vec(),
        ),
        // M42: the body varies by the Cookie header — a body
        // cached under context A's cookies must never be served
        // to context B (the cache is partitioned by context).
        "/personal" => (
            200,
            vec![
                ("content-type".to_string(), "text/plain".to_string()),
                ("cache-control".to_string(), "max-age=60".to_string()),
            ],
            format!("personal for {cookie}").into_bytes(),
        ),
        "/etag" => {
            if if_none_match == "\"v1\"" {
                (
                    304,
                    vec![
                        ("etag".to_string(), "\"v1\"".to_string()),
                        ("cache-control".to_string(), "max-age=60".to_string()),
                    ],
                    Vec::new(),
                )
            } else {
                (
                    200,
                    vec![
                        ("content-type".to_string(), "text/html".to_string()),
                        ("cache-control".to_string(), "max-age=0".to_string()),
                        ("etag".to_string(), "\"v1\"".to_string()),
                        ("last-modified".to_string(), "Wed, 21 Oct 2015 07:28:00 GMT".to_string()),
                    ],
                    b"<title>ETag page</title>".to_vec(),
                )
            }
        }
        "/nocache" => (
            200,
            vec![
                ("content-type".to_string(), "text/html".to_string()),
                ("cache-control".to_string(), "no-store".to_string()),
            ],
            b"<title>No cache</title>".to_vec(),
        ),
        "/slow" => {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            (
                200,
                vec![("content-type".to_string(), "text/html".to_string())],
                b"<title>Slow</title>".to_vec(),
            )
        }
        "/big" => (
            200,
            vec![(
                "content-type".to_string(),
                "application/octet-stream".to_string(),
            )],
            vec![b'x'; 33 * 1024 * 1024],
        ),
        "/search" => (
            200,
            vec![("content-type".to_string(), "text/html".to_string())],
            format!(
                "<title>Search: {}</title>",
                req.uri().query().unwrap_or("")
            )
            .into_bytes(),
        ),
        _ => {
            if let Some(n) = path.strip_prefix("/redirect/") {
                if let Ok(n) = n.parse::<usize>() {
                    if n == 0 {
                        (
                            302,
                            vec![("location".to_string(), "/ok".to_string())],
                            Vec::new(),
                        )
                    } else {
                        (
                            302,
                            vec![(
                                "location".to_string(),
                                format!("/redirect/{}", n - 1),
                            )],
                            Vec::new(),
                        )
                    }
                } else {
                    (404, vec![], b"bad redirect".to_vec())
                }
            } else if path == "/redirect-loop" {
                (
                    302,
                    vec![("location".to_string(), "/redirect-loop".to_string())],
                    Vec::new(),
                )
            } else {
                (404, vec![], b"unknown route".to_vec())
            }
        }
    };

    let mut resp = Response::builder()
        .status(status)
        .body(Full::new(Bytes::from(body)))
        .unwrap();
    // `append` (not `insert`) so repeated headers (Set-Cookie) survive.
    for (k, v) in headers {
        resp.headers_mut().append(
            http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            v.parse().unwrap(),
        );
    }
    Ok(resp)
}
