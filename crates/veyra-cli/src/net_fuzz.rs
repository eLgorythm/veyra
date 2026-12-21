//! `veyra net-fuzz` — mutation fuzzer for the networking layer.
//!
//! Two parts, both under `catch_unwind` with the same deterministic
//! xorshift RNG as the other fuzzers:
//!
//! (a) Random URL strings into `VeyraUrl::resolve` and
//!     `veyra_net::resolve_redirect` (pure functions — runs with or
//!     without the `network` feature).
//! (b) Random bytes served as a raw HTTP response over a local TCP
//!     socket into `HyperClient` (needs the `network` feature).
//!     The server is plain `std::net`: per connection it reads the
//!     request (bounded, short timeout), writes a random response —
//!     valid 200, random status codes, random headers, wrong
//!     `Content-Length`, truncated bodies, garbage before the status
//!     line, or an immediate close — then closes. Closing after
//!     every write bounds each iteration: a fetch can never hang
//!     waiting for more body. The client also runs on short
//!     timeouts (2 s total) as a backstop.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

#[cfg(feature = "network")]
use std::io::{Read, Write};
#[cfg(feature = "network")]
use std::net::TcpStream;
#[cfg(feature = "network")]
use std::time::Duration;

#[cfg(feature = "network")]
use std::net::TcpListener;
#[cfg(feature = "network")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "network")]
use std::sync::Arc;

use crate::fuzz::Rng;
use veyra_core::parse_url;
use veyra_net::resolve_redirect;

const URL_FRAGMENTS: &[&str] = &[
    "http://", "https://", "//", "/", "?", "#", ".", "..", "%", "%2e",
    "%2f", "%00", "example.com", "127.0.0.1", "[::1]", ":80", ":99999",
    "a", "b", " ", "\t", "\n", "\r", "<", ">", "\"", "'", "\\", "|",
    "é", "ß", "€", "→", " ",
];

/// Fragments for random raw HTTP responses (part b, `network` only).
#[cfg(feature = "network")]
const RESPONSE_FRAGMENTS: &[&str] = &[
    "HTTP/1.1 200 OK\r\n", "HTTP/1.1 404 Not Found\r\n",
    "HTTP/1.1 301 Moved Permanently\r\n", "HTTP/1.1 500 Internal Server Error\r\n",
    "HTTP/1.0 200 OK\r\n", "HTTP/2 200\r\n", "GARBAGE\r\n",
    "content-type: text/html\r\n", "content-type: text/plain\r\n",
    "content-length: 0\r\n", "content-length: 5\r\n",
    "content-length: 1000000\r\n", "location: /ok\r\n",
    "set-cookie: a=b\r\n", "x-weird: \r\n", "\r\n",
    "<html><title>x</title></html>", "hello", "\0\0\0",
];

fn random_url(rng: &mut Rng) -> String {
    let n = 1 + rng.next() as usize % 6;
    let mut s = String::new();
    for _ in 0..n {
        s.push_str(URL_FRAGMENTS[rng.next() as usize % URL_FRAGMENTS.len()]);
    }
    // Occasionally mutate a raw byte.
    if rng.next() % 3 == 0 && !s.is_empty() {
        let mut bytes = s.into_bytes();
        let i = rng.next() as usize % bytes.len();
        bytes[i] = rng.next() as u8;
        s = String::from_utf8_lossy(&bytes).into_owned();
    }
    s
}

#[cfg(feature = "network")]
fn random_response(rng: &mut Rng) -> Vec<u8> {
    // ~5% of the time: close immediately, no bytes at all.
    if rng.next() % 20 == 0 {
        return Vec::new();
    }
    let n = 1 + rng.next() as usize % 8;
    let mut out = Vec::new();
    for _ in 0..n {
        let frag = RESPONSE_FRAGMENTS[rng.next() as usize % RESPONSE_FRAGMENTS.len()];
        out.extend_from_slice(frag.as_bytes());
    }
    // Random trailing garbage / truncated body.
    if rng.next() % 2 == 0 {
        let extra = rng.next() as usize % 64;
        for _ in 0..extra {
            out.push(rng.next() as u8);
        }
    }
    out
}

/// Serve one connection: read (bounded) then write a random
/// response, then close. Errors are ignored — this is a fuzzer.
#[cfg(feature = "network")]
fn serve_one(mut stream: TcpStream, rng: &mut Rng) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 4096];
    let _ = stream.read(&mut buf);
    let resp = random_response(rng);
    let _ = stream.write_all(&resp);
    let _ = stream.flush();
}

/// Run part (a) + (b). Returns 0 when no panic was observed.
pub fn run_net_fuzz(iterations: usize, seed: u64) -> i32 {
    let mut rng = Rng(seed);
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);

    // --- Part (a): random URLs into resolve + redirect policy. ---
    println!("veyra net-fuzz: {iterations} iterations, seed 0x{seed:016x}");
    println!("  part (a): random URL strings → VeyraUrl::resolve + resolve_redirect");
    for i in 0..iterations {
        let base_s = random_url(&mut rng);
        let loc_s = random_url(&mut rng);
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(base) = parse_url(&base_s) {
                let _ = base.resolve(&loc_s);
            }
            if let Ok(base) = parse_url(&base_s) {
                let _ = resolve_redirect(&base, &loc_s, rng.next() as usize % 6, 5);
            }
            // Redirect policy on random (status, location) pairs.
            let status = [200u16, 301, 302, 303, 307, 308, 404, 500]
                [rng.next() as usize % 8];
            let _ = veyra_net::is_redirect(status, Some(&loc_s));
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part a) on iteration {i}: base={base_s:?} loc={loc_s:?}");
        }
    }

    // --- Part (b): random raw HTTP responses into HyperClient. ---
    #[cfg(feature = "network")]
    {
        use veyra_net::{HttpClient, HyperClient, NetConfig};

        let stop = Arc::new(AtomicBool::new(false));
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => {
                eprintln!("net-fuzz part (b): cannot bind local server: {e}");
                return 1;
            }
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let stop2 = Arc::clone(&stop);
        let server_seed = seed ^ 0x4E455446555A5A;
        let server = std::thread::spawn(move || {
            let mut rng = Rng(server_seed);
            let _ = listener.set_nonblocking(true);
            loop {
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => serve_one(stream, &mut rng),
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        let mut config = NetConfig::default();
        config.connect_timeout = Duration::from_secs(1);
        config.total_timeout = Duration::from_secs(2);
        let mut client = match HyperClient::new(config) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("net-fuzz part (b): cannot build client: {e}");
                stop.store(true, Ordering::Relaxed);
                let _ = server.join();
                return 1;
            }
        };
        println!("  part (b): random raw HTTP responses on 127.0.0.1:{port} → HyperClient");
        let url = format!("http://127.0.0.1:{port}/fuzz");
        for i in 0..iterations {
            let started = Instant::now();
            let result = catch_unwind(AssertUnwindSafe(|| client.fetch("default", &url)));
            let elapsed = started.elapsed().as_micros();
            if elapsed > slowest.0 {
                slowest = (elapsed, i);
            }
            match result {
                Err(_) => {
                    panics += 1;
                    eprintln!("PANIC (part b) on iteration {i}");
                }
                Ok(Err(_)) => { /* expected: most random responses are errors */ }
                Ok(Ok(resp)) => {
                    // A 200 with a body must be readable without panicking.
                    let _ = resp.text_lossy();
                }
            }
            if (i + 1) % 500 == 0 {
                println!("  {}/{} iterations, {panics} panics", i + 1, iterations);
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
    }
    #[cfg(not(feature = "network"))]
    {
        println!("  part (b) skipped: build without the `network` feature");
    }

    println!(
        "net-fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
