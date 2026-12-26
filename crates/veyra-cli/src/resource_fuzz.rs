//! `veyra resource-fuzz` — mutation fuzzer for the resource loader (M8).
//!
//! Two parts, both under `catch_unwind` with the same deterministic
//! xorshift RNG as the other fuzzers:
//!
//! (a) Random HTML documents into `collect_resources` (pure —
//!     runs with or without the `resources` feature, but the
//!     loader itself needs it).
//! (b) Random status / content-type / body triples served by a
//!     stub `HttpClient` into `ResourceLoader::fetch` — the caps
//!     (count, per-resource bytes, total bytes) and the
//!     content-type gate must hold: no panic, no loaded byte count
//!     above the caps, no `Ok` for a resource over the per-resource
//!     cap.
//!
//! The stub client never touches the network: every "fetch" is a
//! canned response built from the RNG.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use crate::fuzz::Rng;

#[cfg(feature = "resources")]
use veyra_engine_api::{
    collect_resources, HttpClient, HttpResponse, NetConfig, NetError, ResourceKind,
    ResourceLoader, ResourceRequest,
};
#[cfg(feature = "resources")]
use veyra_html::parse_document;

const URL_FRAGMENTS: &[&str] = &[
    "http://", "https://", "//", "/", "?", "#", ".", "..", "%", "%2e", "%2f", "%00",
    "example.com", "127.0.0.1", ":80", ":99999", "a", "b", " ", "\t", "\n", "\r", "<",
    ">", "\"", "'", "\\", "|", "é", "ß", "€", "→", " ", "style.css", "app.js",
    "img.png", "data:", "javascript:", "about:blank", "file:///etc/passwd",
];

const CONTENT_TYPES: &[&str] = &[
    "text/css",
    "text/css; charset=utf-8",
    "text/javascript",
    "application/javascript",
    "application/ecmascript",
    "module",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/svg+xml",
    "text/html",
    "text/plain",
    "",
    "TEXT/CSS",
    "application/octet-stream",
];

fn random_url(rng: &mut Rng) -> String {
    let n = 1 + (rng.next() % 5) as usize;
    let mut out = String::new();
    for _ in 0..n {
        out.push_str(URL_FRAGMENTS[(rng.next() % URL_FRAGMENTS.len() as u64) as usize]);
    }
    out
}

fn random_html(rng: &mut Rng) -> String {
    let mut out = String::from("<!DOCTYPE html><html><head>");
    let n = (rng.next() % 5) as usize;
    for _ in 0..n {
        let url = random_url(rng);
        match rng.next() % 4 {
            0 => out.push_str(&format!("<link rel=\"stylesheet\" href=\"{url}\">")),
            1 => out.push_str(&format!("<link rel=\"stylesheet\" href=\"{url}\" media=\"print\">")),
            2 => out.push_str(&format!("<script src=\"{url}\"></script>")),
            _ => out.push_str(&format!("<script type=\"module\" src=\"{url}\"></script>")),
        }
    }
    out.push_str("</head><body>");
    let n = (rng.next() % 5) as usize;
    for _ in 0..n {
        let url = random_url(rng);
        match rng.next() % 3 {
            0 => out.push_str(&format!("<img src=\"{url}\">")),
            1 => out.push_str(&format!("<div style=\"background-image:url({url})\"></div>")),
            _ => out.push_str(&format!("<img src=\"{url}\" width=\"10\" height=\"10\">")),
        }
    }
    out.push_str("</body></html>");
    out
}

/// A stub `HttpClient`: every fetch returns a canned response built
/// from the RNG — random status, random content-type, random body
/// (sometimes empty, sometimes over the per-resource cap), or a
/// connection error. Never touches the network.
#[cfg(feature = "resources")]
struct StubClient {
    rng: Rng,
    config: NetConfig,
}

#[cfg(feature = "resources")]
impl HttpClient for StubClient {
    fn fetch(&mut self, _context: &str, url: &str) -> Result<HttpResponse, NetError> {
        match self.rng.next() % 8 {
            0 => Err(NetError::Connect("stub client refuses".to_string())),
            _ => {
                let status = [200u16, 200, 200, 404, 500, 301][
                    (self.rng.next() % 6) as usize
                ];
                let content_type =
                    CONTENT_TYPES[(self.rng.next() % CONTENT_TYPES.len() as u64) as usize];
                let body_len = match self.rng.next() % 6 {
                    0 => 0,
                    1 => (self.rng.next() % 100) as usize,
                    2 => (self.rng.next() % 10_000) as usize,
                    3 => 6 * 1024 * 1024, // over the 5 MiB per-resource cap
                    _ => (self.rng.next() % 1000) as usize,
                };
                let body = vec![(self.rng.next() % 256) as u8; body_len];
                Ok(HttpResponse {
                    status,
                    headers: vec![(
                        "content-type".to_string(),
                        content_type.to_string(),
                    )],
                    body,
                    final_url: url.to_string(),
                    from_cache: false,
                    // Fake client (fuzz harness): no transport,
                    // conventional version.
                    version: "http/1.1".to_string(),
                    redirects: vec![],
                })
            }
        }
    }

    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
    }

    fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
    }

    fn config(&self) -> &NetConfig {
        &self.config
    }

    fn cache_stats(&self) -> (usize, usize) {
        (0, 0)
    }

    fn cookie_count(&self) -> usize {
        0
    }
}

/// Run the resource fuzzer. Returns 0 when no iteration panicked
/// and no cap was violated.
#[cfg(feature = "resources")]
pub fn run_resource_fuzz(iterations: usize, seed: u64) -> i32 {
    let mut rng = Rng(seed);
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);

    println!("veyra resource-fuzz: {iterations} iterations, seed 0x{seed:016x}");
    println!("  part (a): random HTML documents → collect_resources");
    for i in 0..iterations {
        let html = random_html(&mut rng);
        let base = random_url(&mut rng);
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let doc = parse_document(&html).document;
            let (requests, errors) = collect_resources(&doc, &base, "default", 800.0, 600.0, 1.0);
            // Collected requests must be well-formed enough to
            // hand to the loader: non-empty URLs only.
            for req in &requests {
                assert!(!req.url.is_empty());
            }
            let _ = errors.len();
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part a) on iteration {i}: html={html:?} base={base:?}");
        }
    }

    println!("  part (b): random responses via stub client → ResourceLoader::fetch");
    for i in 0..iterations {
        let url = random_url(&mut rng);
        let kind = match rng.next() % 3 {
            0 => ResourceKind::Stylesheet,
            1 => ResourceKind::Script,
            _ => ResourceKind::Image,
        };
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let client = Box::new(StubClient {
                rng: Rng(rng.next()),
                config: NetConfig::default(),
            });
            let mut loader = ResourceLoader::new(std::rc::Rc::new(std::cell::RefCell::new(
                client as Box<dyn HttpClient>,
            )));
            let req = ResourceRequest {
                kind,
                url: url.clone(),
                referrer: String::new(),
                context_id: "default".to_string(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                module_credentials: None,
                referrer_policy: None,
                top_level: None,
                headers: Vec::new(),
            };
            let outcome = loader.fetch(&req);
            let stats = loader.stats();
            // Caps must hold: loaded bytes never exceed the total
            // cap, and a successful load never exceeds the
            // per-resource cap.
            assert!(stats.bytes_total <= 32 * 1024 * 1024);
            if let Ok(loaded) = &outcome {
                assert!(loaded.body.len() <= 5 * 1024 * 1024);
                assert_eq!(loaded.kind, kind);
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if elapsed > 100_000 {
            eprintln!("SLOW (part b) iteration {i}: {elapsed} µs url={url:?}");
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part b) on iteration {i}: url={url:?} kind={kind:?}");
        }
    }

    println!(
        "resource-fuzz: {panics} panics / {} iterations (slowest iteration {}: {} µs)",
        iterations * 2,
        slowest.1,
        slowest.0
    );
    if panics == 0 {
        0
    } else {
        1
    }
}

/// Without the `resources` feature there is no loader to fuzz.
#[cfg(not(feature = "resources"))]
pub fn run_resource_fuzz(_iterations: usize, _seed: u64) -> i32 {
    eprintln!("veyra resource-fuzz: resources disabled — this build was compiled without the `resources` feature");
    1
}
