//! `veyra bench` — parser benchmarks on deterministic generated inputs.
//!
//! Small (~600 B, the basic fixture), medium (~100 KB) and large (~2 MB)
//! of repeated article markup. Each size is warmed up, then run N times;
//! the reported time is the median. Throughput is input bytes per second
//! of *parsing* (tokenize + tree build, no serialization).

use std::time::{Duration, Instant};

use veyra_dom::node_count;
use veyra_html::parse_document;

fn article_markup(repeat: usize) -> String {
    let mut out = String::from("<!DOCTYPE html><html><head><title>Bench</title></head><body>");
    for i in 0..repeat {
        out.push_str(&format!(
            "<article><h2>Heading {i}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>"
        ));
    }
    out.push_str("</body></html>");
    out
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn bench_one(name: &str, input: &str) {
    // Warmup.
    for _ in 0..3 {
        let _ = parse_document(input);
    }
    let mut times = Vec::new();
    let mut nodes = 0usize;
    for _ in 0..7 {
        let started = Instant::now();
        let out = parse_document(input);
        times.push(started.elapsed());
        nodes = node_count(&out.document.root);
    }
    let med = median(times);
    let secs = med.as_secs_f64();
    let mb_s = input.len() as f64 / secs / 1_000_000.0;
    println!(
        "{name:8} {:>8} bytes  median {:>7.2} ms  {:>7.2} MB/s  {nodes} nodes",
        input.len(),
        med.as_secs_f64() * 1000.0,
        mb_s
    );
}

/// Run all benchmarks. `profile` (from `veyra bench --profile`,
/// M12 Fase A) additionally prints the per-phase layout table +
/// probe counters after each layout bench; without it the output
/// is exactly the M11 table. `real_text` (from `veyra bench
/// --real-text`, M14) shapes the layout benches with real fonts
/// (RealFontMeasurer, feature `real-text`); the paint/composite/
/// resize benches stay on the fallback measurer. Real-text
/// numbers are a DIFFERENT WORKLOAD — never compare their
/// absolute ms to fallback numbers as before/after; shares only.
pub fn run_bench(profile: bool, real_text: bool) {
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let small = std::fs::read_to_string("tests/fixtures/basic.html")
        .unwrap_or_else(|_| article_markup(3));
    println!("parser benchmark (parse_document, median of 7, {build} build)");
    bench_one("small", &small);
    bench_one("medium", &article_markup(450));
    bench_one("large", &article_markup(13500));
    run_css_bench();
    run_layout_bench(profile, real_text);
    run_paint_bench();
    run_compositor_bench();
    #[cfg(feature = "network")]
    run_net_bench();
    #[cfg(feature = "js")]
    run_js_bench();
    #[cfg(all(feature = "network", feature = "resources"))]
    run_resource_bench();
    #[cfg(all(feature = "network", feature = "js", feature = "resources"))]
    run_goto_bench();
    #[cfg(all(feature = "js", feature = "network", feature = "resources"))]
    run_module_bench();
    #[cfg(feature = "style-profiling")]
    run_style_profile_bench();
    run_resize_bench();
}

/// M12 Fase C: resize/reflow bench — Engine-based, median of 7.
/// A media-heavy page (several breakpoints) is laid out once at
/// 800px; each timed run sweeps 800→400→800→1200→800 (4 resizes,
/// each followed by `layout`). The reported sweep time includes
/// the style recompiles (one per resize on the media page — the
/// count is printed); the per-phase table covers only the 28
/// layout passes (7 runs × 4 resizes), so it partitions the
/// layout part of the sweep. The plain variant is the same page
/// with the `@media` rules stripped: its sweep is layout-only
/// (no style recompute), which is the B2 dirty-flag claim in
/// numbers.
fn run_resize_bench() {
    println!("resize benchmarks (Engine resize+layout sweep 800->400->800->1200->800, median of 7)");
    bench_resize("resize-media", &gen_responsive_page(true));
    bench_resize("resize-plain", &gen_responsive_page(false));
}

fn bench_resize(name: &str, html: &str) {
    use veyra_engine_api::{Config, Engine};
    let mut engine = Engine::new(Config::default());
    engine.load_html("file://bench", html);
    engine.layout(800.0, 600.0);
    // Warmup sweeps.
    for _ in 0..3 {
        for w in [400.0, 800.0, 1200.0, 800.0] {
            engine.resize(w, 600.0);
            engine.layout(w, 600.0);
        }
    }
    // Reset AFTER warmup so the table covers exactly the 7 timed
    // runs = 28 layout passes (`reset_probe_stats` also resets
    // the phase counters — see probe_stats.rs).
    veyra_layout::reset_probe_stats();
    let mut times = Vec::new();
    let mut style_recomputes = 0u64;
    for _ in 0..7 {
        let v0 = engine.style_version();
        let started = Instant::now();
        for w in [400.0, 800.0, 1200.0, 800.0] {
            engine.resize(w, 600.0);
            engine.layout(w, 600.0);
        }
        times.push(started.elapsed());
        style_recomputes += engine.style_version() - v0;
    }
    let med = median(times);
    println!(
        "{name:14} sweep median {:>7.2} ms  per-resize {:>7.2} ms  style-recomputes/sweep {}",
        med.as_secs_f64() * 1000.0,
        med.as_secs_f64() * 1000.0 / 4.0,
        style_recomputes / 7,
    );
    print_phase_table(28);
}

/// M12 Fase C fixture: a media-heavy page — a 120-card grid, a
/// 12-item flex row, and five `@media` breakpoints (1200 / 800 /
/// 600 / 400 px + portrait orientation) that change the grid
/// columns, the flex direction, the font size and the card
/// height. With `media` false the same page without any `@media`
/// rule (the layout-only control for the resize bench).
fn gen_responsive_page(media: bool) -> String {
    let mut out = String::from(
        "<!DOCTYPE html><html><head><style>\
        body { margin: 0; font-size: 16px; }\
        .grid { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 8px; }\
        .card { height: 40px; }\
        .row { display: flex; gap: 8px; }\
        .row > div { flex: 1; height: 20px; }",
    );
    if media {
        out.push_str(
            "@media (max-width: 1200px) { .grid { grid-template-columns: 1fr 1fr; } }\
             @media (max-width: 800px) { .grid { grid-template-columns: 1fr; } .row { flex-direction: column; } }\
             @media (max-width: 600px) { body { font-size: 14px; } .card { height: 30px; } }\
             @media (max-width: 400px) { body { font-size: 12px; } .card { height: 24px; } }\
             @media (orientation: portrait) { .row { gap: 4px; } }",
        );
    }
    out.push_str("</style></head><body><div class=\"grid\">");
    for i in 0..120 {
        out.push_str(&format!("<div class=\"card\">card {i} text here</div>"));
    }
    out.push_str("</div><div class=\"row\">");
    for i in 0..12 {
        out.push_str(&format!("<div>item {i}</div>"));
    }
    out.push_str("</div></body></html>");
    out
}

/// JavaScript benchmarks (M7): median of 7, release. Boa has no
/// JIT, so the 1e6-iteration loop is slow — reported honestly, not
/// tuned. The DOM-mutation batch measures 100 `appendChild` calls
/// plus the re-render (`composite_now`) that follows.
#[cfg(feature = "js")]
fn run_js_bench() {
    use veyra_engine_api::{Config, Engine};
    use veyra_js::BoaRuntime;

    println!("js benchmarks (median of 7, release)");

    // Context creation (includes install_globals + prototypes).
    let mut times = Vec::new();
    for _ in 0..3 {
        let _ = BoaRuntime::new_empty();
    }
    for _ in 0..7 {
        let started = Instant::now();
        let _ = BoaRuntime::new_empty();
        times.push(started.elapsed());
    }
    let med = median(times);
    println!(
        "{:14} context-create  median {:>7.2} ms",
        "js",
        med.as_secs_f64() * 1000.0,
    );

    // Trivial eval (fresh runtime each run, so this includes no
    // context creation — only parse + execute of `1+2`).
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let _ = rt.eval("1+2", "bench");
    }
    for _ in 0..7 {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let started = Instant::now();
        let _ = rt.eval("1+2", "bench");
        times.push(started.elapsed());
    }
    let med = median(times);
    println!(
        "{:14} trivial-eval    median {:>7.2} µs",
        "js",
        med.as_secs_f64() * 1_000_000.0,
    );

    // 1e6-iteration loop (no JIT — expect slow).
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let _ = rt.eval("let s=0; for(let i=0;i<1000000;i++){s+=i;} s", "bench");
    }
    for _ in 0..7 {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let started = Instant::now();
        let value = rt.eval("let s=0; for(let i=0;i<1000000;i++){s+=i;} s", "bench");
        times.push(started.elapsed());
        let _ = value;
    }
    let med = median(times);
    println!(
        "{:14} loop-1e6        median {:>7.2} ms",
        "js",
        med.as_secs_f64() * 1000.0,
    );

    // Script run on a generated doc (10 inline scripts).
    let mut doc = String::from("<!DOCTYPE html><html><head><title>B</title></head><body><div id=\"root\"></div>");
    for i in 0..10 {
        doc.push_str(&format!(
            "<script>window.__b = (window.__b || 0) + {i}; document.getElementById('root').textContent = 'n' + window.__b;</script>"
        ));
    }
    doc.push_str("</body></html>");
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut engine = Engine::new(Config::default());
        engine.load_html("file://bench", &doc);
    }
    for _ in 0..7 {
        let mut engine = Engine::new(Config::default());
        let started = Instant::now();
        engine.load_html("file://bench", &doc);
        times.push(started.elapsed());
    }
    let med = median(times);
    println!(
        "{:14} scripts-10      median {:>7.2} ms  (load + run, 10 inline scripts)",
        "js",
        med.as_secs_f64() * 1000.0,
    );

    // DOM mutation batch: 100 appendChild + re-render.
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut engine = Engine::new(Config::default());
        engine.load_html(
            "file://bench",
            "<!DOCTYPE html><html><body><div id=\"root\"></div><script>for(let i=0;i<100;i++){let d=document.createElement('div');d.textContent='x'+i;document.getElementById('root').appendChild(d);}</script></body></html>",
        );
        let _ = engine.composite_now();
    }
    for _ in 0..7 {
        let mut engine = Engine::new(Config::default());
        let started = Instant::now();
        engine.load_html(
            "file://bench",
            "<!DOCTYPE html><html><body><div id=\"root\"></div><script>for(let i=0;i<100;i++){let d=document.createElement('div');d.textContent='x'+i;document.getElementById('root').appendChild(d);}</script></body></html>",
        );
        let _ = engine.composite_now();
        times.push(started.elapsed());
    }
    let med = median(times);
    println!(
        "{:14} mutate-100      median {:>7.2} ms  (100 appendChild + composite_now)",
        "js",
        med.as_secs_f64() * 1000.0,
    );
}

/// Networking benchmarks (M6): local server only, median of 7.
/// Local numbers are a floor, not internet performance.
#[cfg(feature = "network")]
fn run_net_bench() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use veyra_engine_api::{HttpClient, HyperClient, NetConfig};

    // Tiny deterministic HTTP server on 127.0.0.1:0. Thread per
    // connection; keep-alive loop per connection.
    fn respond(stream: &mut TcpStream, path: &str) {
        let (status, headers, body): (&str, String, Vec<u8>) = match path {
            "/ok" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: max-age=60\r\n".to_string(),
                b"<html><head><title>Bench</title></head><body>hi</body></html>".to_vec(),
            ),
            "/ok-nocache" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<html><head><title>Bench</title></head><body>hi</body></html>".to_vec(),
            ),
            "/big" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                {
                    let mut b = b"<html><body>".to_vec();
                    b.extend(std::iter::repeat(b'x').take(1024 * 1024));
                    b.extend_from_slice(b"</body></html>");
                    b
                },
            ),
            "/r3" => ("302 Found", "location: /r2\r\ncache-control: no-store\r\n".to_string(), Vec::new()),
            "/r2" => ("302 Found", "location: /r1\r\ncache-control: no-store\r\n".to_string(), Vec::new()),
            "/r1" => ("302 Found", "location: /ok-nocache\r\ncache-control: no-store\r\n".to_string(), Vec::new()),
            _ => ("404 Not Found", "content-type: text/html\r\n".to_string(), b"nope".to_vec()),
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
            body.len()
        );
        // One write (and TCP_NODELAY, set by the caller): two small
        // writes here used to trip Nagle/delayed-ACK on loopback
        // and made the redirect bench read ~41 ms (2026-11-07).
        let mut out = resp.into_bytes();
        out.extend_from_slice(&body);
        let _ = stream.write_all(&out);
        let _ = stream.flush();
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bench server bind");
    let port = listener.local_addr().expect("bench server addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            // No Nagle on the bench server: small responses must
            // not wait for a delayed ACK (see `respond`).
            let _ = stream.set_nodelay(true);
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]);
                            let path = text
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            respond(&mut stream, &path);
                        }
                    }
                }
            });
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    println!("network benchmarks (local server 127.0.0.1:{port}, median of 7 — a floor, not internet performance)");

    // Cold fetch: fresh client per iteration (includes runtime creation).
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut c = HyperClient::new(NetConfig::default()).expect("bench client");
        let _ = c.fetch("default", &format!("{base}/ok"));
    }
    for _ in 0..7 {
        let mut c = HyperClient::new(NetConfig::default()).expect("bench client");
        let started = Instant::now();
        let _ = c.fetch("default", &format!("{base}/ok"));
        times.push(started.elapsed());
    }
    let med = median(times);
    println!("{:14} cold-fetch  median {:>7.2} ms", "net-cold", med.as_secs_f64() * 1000.0);

    // Cached fetch + 3-redirect fetch + 1 MiB fetch on one client.
    let mut client = HyperClient::new(NetConfig::default()).expect("bench client");
    for _ in 0..3 {
        let _ = client.fetch("default", &format!("{base}/ok"));
        let _ = client.fetch("default", &format!("{base}/r3"));
        let _ = client.fetch("default", &format!("{base}/big"));
    }
    let mut times = Vec::new();
    let mut from_cache = false;
    for _ in 0..7 {
        let started = Instant::now();
        if let Ok(r) = client.fetch("default", &format!("{base}/ok")) {
            from_cache = r.from_cache;
        }
        times.push(started.elapsed());
    }
    let med = median(times);
    println!(
        "{:14} cached-fetch median {:>7.2} ms  from_cache={from_cache}",
        "net-cached",
        med.as_secs_f64() * 1000.0
    );
    let mut times = Vec::new();
    for _ in 0..7 {
        let started = Instant::now();
        let _ = client.fetch("default", &format!("{base}/r3"));
        times.push(started.elapsed());
    }
    let med = median(times);
    println!("{:14} redirect-3   median {:>7.2} ms", "net-redirect", med.as_secs_f64() * 1000.0);
    let mut times = Vec::new();
    let mut bytes = 0usize;
    for _ in 0..7 {
        let started = Instant::now();
        if let Ok(r) = client.fetch("default", &format!("{base}/big")) {
            bytes = r.body.len();
        }
        times.push(started.elapsed());
    }
    let med = median(times);
    let mb_s = bytes as f64 / med.as_secs_f64() / 1_000_000.0;
    println!(
        "{:14} body-1mib    median {:>7.2} ms  {:>7.2} MB/s  {bytes} bytes",
        "net-1mib",
        med.as_secs_f64() * 1000.0,
        mb_s
    );
}

fn css_input(repeat: usize) -> String {
    let mut out = String::new();
    for i in 0..repeat {
        out.push_str(&format!(
            "div.item{i} {{ color: #{:06x}; margin: 1px 2px; font-size: 14px; }} \
             p:nth-child(2n+1) {{ font-weight: bold; }} \
             a[href^=\"https\"] {{ color: blue; }} \
             @media screen {{ .wrap {{ display: block; }} }}\n",
            0x100000 + (i * 37) % 0xEFFFFF
        ));
    }
    out
}

fn bench_css<F: FnMut() -> usize>(name: &str, input_len: usize, mut f: F) {
    for _ in 0..3 {
        let _ = f();
    }
    let mut times = Vec::new();
    let mut units = 0usize;
    for _ in 0..7 {
        let started = Instant::now();
        units = f();
        times.push(started.elapsed());
    }
    let med = median(times);
    let secs = med.as_secs_f64();
    let mb_s = if secs > 0.0 { input_len as f64 / secs / 1_000_000.0 } else { 0.0 };
    println!(
        "{name:14} {:>8} bytes  median {:>7.2} ms  {:>7.2} MB/s  {units} units",
        input_len,
        med.as_secs_f64() * 1000.0,
        mb_s
    );
}

fn run_css_bench() {
    use veyra_css::{tokenize, SelectorList, Stylesheet};
    use veyra_style::StyleEngine;
    let css = css_input(200); // ~30 KB of CSS
    println!("CSS benchmarks (median of 7)");
    bench_css("css-tokenize", css.len(), || tokenize(&css).len());
    bench_css("css-parse", css.len(), || Stylesheet::parse(&css).rules.len());
    let selectors = "div.wrap > p.item:first-child, a[href^=\"https\"]:not(.x), ul li:nth-child(2n+1)";
    bench_css("selector-parse", selectors.len(), || {
        SelectorList::parse(selectors).map(|s| s.0.len()).unwrap_or(0)
    });
    // Selector matching + style computation on a generated document.
    let mut html = String::from("<html><head></head><body><div class=\"wrap\">");
    for i in 0..200 {
        html.push_str(&format!("<p class=\"item{i}\">text {i}</p>"));
    }
    html.push_str("</div></body></html>");
    let doc = parse_document(&html).document;
    let sheet = Stylesheet::parse(&css);
    let style_len = css.len() + html.len();
    bench_css("style-compute", style_len, || {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(sheet.clone());
        engine.compute(&doc).len()
    });
}

fn gen_blocks(n: usize) -> String {
    let mut out = String::from("<html><head></head><body style=\"margin:0\">");
    for i in 0..n {
        out.push_str(&format!(
            "<div style=\"width:100px;height:20px;margin:2px\">block {i}</div>"
        ));
    }
    out.push_str("</body></html>");
    out
}

fn gen_deep(depth: usize) -> String {
    let mut out = String::from("<html><head></head><body style=\"margin:0\">");
    for _ in 0..depth {
        out.push_str("<div style=\"padding:1px\">");
    }
    out.push_str("bottom");
    for _ in 0..depth {
        out.push_str("</div>");
    }
    out.push_str("</body></html>");
    out
}

fn gen_inline_words(words: usize) -> String {
    let mut out = String::from(
        "<html><head></head><body style=\"margin:0\"><div style=\"width:400px\">",
    );
    for i in 0..words {
        out.push_str(&format!("word{i} "));
    }
    out.push_str("</div></body></html>");
    out
}

fn bench_layout(
    name: &str,
    html: &str,
    profile: bool,
    measurer: &dyn veyra_layout::TextMeasurer,
    print_counters: bool,
) {
    use veyra_layout::{layout_document, LayoutSize};
    use veyra_style::{collect_author_stylesheets, StyleEngine};
    let doc = parse_document(html).document;
    let mut style_engine = StyleEngine::new();
    let (sheets, _ext) = collect_author_stylesheets(&doc);
    for sheet in sheets {
        style_engine.add_author_stylesheet(sheet);
    }
    let styles = style_engine.compute(&doc);
    let viewport = LayoutSize::new(800.0, 600.0);
    // Warmup.
    for _ in 0..3 {
        let _ = layout_document(&doc, &styles, viewport, measurer);
    }
    if profile {
        // Reset AFTER warmup so the table covers exactly the 7
        // timed runs (`reset_probe_stats` also resets the phase
        // counters — see probe_stats.rs).
        veyra_layout::reset_probe_stats();
    }
    if print_counters {
        // Same discipline for the measurer counters: warmup
        // shaping must not pollute the 7 timed runs.
        measurer.reset_measurer_stats();
    }
    let mut times = Vec::new();
    let mut nodes = 0usize;
    for _ in 0..7 {
        let started = Instant::now();
        let tree = layout_document(&doc, &styles, viewport, measurer);
        times.push(started.elapsed());
        nodes = tree.element_count();
    }
    let med = median(times);
    println!(
        "{name:14} {:>8} bytes  median {:>7.2} ms  {nodes} layout nodes",
        html.len(),
        med.as_secs_f64() * 1000.0,
    );
    if profile {
        print_phase_table(7);
        print_sub_table(7);
    }
    if print_counters {
        print_measurer_stats(measurer.measurer_stats());
    }
}

/// Print the M18 sub-bucket table for the just-timed `runs`
/// `layout_document` calls: timed buckets (total + per run +
/// calls + share of the parent phase) and the count-only
/// buckets. Residuals are the parent phase total minus the
/// timed buckets — measured, not assumed. The tree residual
/// contains the tag-lowercase cost (count × micro-benchmark
/// unit, estimated in docs, not in this table) plus node
/// assembly plus sub-timer overhead; the seg residual
/// (`seg-of-seg`, M20) holds the untimed segmentation work
/// (the `collect_atoms` prologue, the atomic branch, loop
/// mechanics) plus sub-timer bookkeeping (M19 §15.2). The
/// M19 residual buckets further split the tree residual
/// (`resid-*` lines); their remainder is `resid-of-resid`.
fn print_sub_table(runs: usize) {
    use veyra_layout::{phase_stats, sub_stats};
    let stats = sub_stats();
    let phases = phase_stats();
    print_sub_stats(
        &stats,
        runs,
        phases.tree_build.millis(),
        phases.inline_segmentation.millis(),
    );
}

/// The same table for an explicit snapshot (the cumulative
/// across fixtures): `tree_total_ms` / `seg_total_ms` are the
/// summed parent-phase totals.
fn print_sub_stats(
    stats: &veyra_layout::SubStats,
    runs: usize,
    tree_total_ms: f64,
    seg_total_ms: f64,
) {
    use veyra_layout::SubBucket;
    let share = |millis: f64, total: f64| {
        if total > 0.0 {
            millis / total * 100.0
        } else {
            0.0
        }
    };
    println!("  sub-buckets ({runs} runs):");
    for bucket in [
        SubBucket::TreeStyleIndex,
        SubBucket::TreeTextConvert,
        SubBucket::TreeChildrenClone,
    ] {
        let s = stats.bucket(bucket);
        println!(
            "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>6} calls  {:>5.1}% of tree-build",
            bucket.name(),
            s.millis(),
            s.millis() / runs as f64,
            s.calls,
            share(s.millis(), tree_total_ms),
        );
    }
    let tree_resid = tree_total_ms - stats.tree_timed_millis();
    println!(
        "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>5.1}% of tree-build",
        "tree-resid",
        tree_resid,
        tree_resid / runs as f64,
        share(tree_resid, tree_total_ms),
    );
    // M19 residual split: the five timed residual buckets
    // (share of tree-build) plus the residual-of-residual —
    // the tree residual minus all timed tree buckets. The
    // residual-of-residual holds the img check, the
    // `display:contents` splice, borrows (count × unit,
    // estimated in docs) and sub-timer overhead.
    for bucket in [
        SubBucket::ResidStyleLookupCollect,
        SubBucket::ResidStyleLookupBuild,
        SubBucket::ResidStyleResolves,
        SubBucket::ResidNodeBuild,
        SubBucket::ResidWrap,
    ] {
        let s = stats.bucket(bucket);
        println!(
            "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>6} calls  {:>5.1}% of tree-build",
            bucket.name(),
            s.millis(),
            s.millis() / runs as f64,
            s.calls,
            share(s.millis(), tree_total_ms),
        );
    }
    let resid_of_resid = tree_resid - stats.resid_timed_millis();
    println!(
        "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>5.1}% of tree-build",
        "resid-of-resid",
        resid_of_resid,
        resid_of_resid / runs as f64,
        share(resid_of_resid, tree_total_ms),
    );
    for bucket in [
        SubBucket::SegTokenize,
        SubBucket::SegRecursion,
        SubBucket::SegCharScan,
        SubBucket::SegFrames,
    ] {
        let s = stats.bucket(bucket);
        println!(
            "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>6} calls  {:>5.1}% of segmentation",
            bucket.name(),
            s.millis(),
            s.millis() / runs as f64,
            s.calls,
            share(s.millis(), seg_total_ms),
        );
    }
    // M20: the residual of the whole segmentation phase
    // (`seg-of-seg`) — the phase total minus all four timed
    // seg buckets. It holds untimed work (the `collect_atoms`
    // prologue, the atomic branch, loop mechanics) plus
    // sub-timer bookkeeping (M19 §15.2: ~105 ns per timer
    // lands in the phase total but outside every bucket).
    // The old `seg-resid` line (tokenize + recursion only)
    // is subsumed by this: the four buckets partition the
    // phase up to the untimed remainder.
    let seg_of_seg = seg_total_ms - stats.seg_timed_millis();
    println!(
        "    {:18} {:>8.2} ms total  {:>7.2} ms/run  {:>5.1}% of segmentation",
        "seg-of-seg",
        seg_of_seg,
        seg_of_seg / runs as f64,
        share(seg_of_seg, seg_total_ms),
    );
    println!(
        "    counts: tag-lower {}, atom-path {}, is-replaced {}, placeholder {}, resid-borrow {}, resid-node-push {}, seg-prologue {}, seg-atomic-push {}",
        stats.tree_tag_lower,
        stats.seg_atom_path_clone,
        stats.seg_is_replaced_lower,
        stats.seg_placeholder_replace,
        stats.resid_borrow,
        stats.resid_node_push,
        stats.seg_prologue,
        stats.seg_atomic_push,
    );
}

/// Print the M12 per-phase table for the just-timed `runs`
/// `layout_document` calls: exclusive ms per phase (total + per
/// run), call counts, and each phase's share of the summed phases.
/// The summed phases should approximately equal the median total
/// printed above — the phases partition the pass.
fn print_phase_table(runs: usize) {
    use veyra_layout::{phase_stats, probe_stats, ALL_PHASES};
    let stats = phase_stats();
    let probes = probe_stats();
    let total = stats.total_millis();
    println!("  phases ({runs} runs, exclusive):");
    for phase in ALL_PHASES {
        let s = stats.get(phase);
        let share = if total > 0.0 {
            s.millis() / total * 100.0
        } else {
            0.0
        };
        println!(
            "    {:11} {:>8.2} ms total  {:>7.2} ms/run  {:>6} calls  {:>5.1}%",
            phase.name(),
            s.millis(),
            s.millis() / runs as f64,
            s.calls,
            share,
        );
    }
    println!("    {:11} {:>8.2} ms total (sum of phases)", "sum", total);
    println!(
        "    probes: {} clones, {} layouts, {:.2} ms",
        probes.clones,
        probes.layouts,
        probes.millis(),
    );
}

fn run_layout_bench(profile: bool, real_text: bool) {
    println!("layout benchmarks (layout_document incl. tree build, median of 7)");
    // M14: real-text mode constructs ONE RealFontMeasurer per
    // bench process (font loading is not per-fixture) and passes
    // it to every `bench_layout` call. `face_count()` is printed
    // up front and 0 faces aborts — a real-text run with no
    // fonts would silently measure the fallback.
    #[cfg(feature = "real-text")]
    if real_text {
        use veyra_layout::{MeasurerStats, RealFontMeasurer};
        let measurer = RealFontMeasurer::new();
        let faces = measurer.face_count();
        println!("real-text mode: {faces} font faces loaded (rustybuzz shaping; a DIFFERENT workload — absolute ms are NOT comparable to fallback numbers)");
        if faces == 0 {
            eprintln!(
                "veyra bench --real-text: no system fonts found (face_count() == 0) — cannot measure real text."
            );
            std::process::exit(1);
        }
        let mut cumulative = MeasurerStats::default();
        run_layout_bench_with(profile, &measurer, true, &mut cumulative);
        println!("  measurer cumulative (all layout fixtures, timed runs only):");
        print_measurer_stats(cumulative);
        // M15: the face cache leaks one copy of each distinct
        // font file for the process lifetime — print the total
        // so the bound is visible in every real-text run
        // (expect 1–2 fonts, a few hundred KB).
        println!(
            "  leaked font bytes (M15 face cache): {} bytes",
            measurer.leaked_font_bytes()
        );
        return;
    }
    #[cfg(not(feature = "real-text"))]
    let _ = real_text; // Unreachable: main.rs fails loudly first.
    let measurer = veyra_layout::FallbackMeasurer;
    run_layout_bench_with(profile, &measurer, false, &mut veyra_layout::MeasurerStats::default());
}

/// The frozen layout fixture set, run against one measurer.
/// `print_counters` (real-text mode only) prints the per-fixture
/// measurer counters and accumulates them into `cumulative`.
fn run_layout_bench_with(
    profile: bool,
    measurer: &dyn veyra_layout::TextMeasurer,
    print_counters: bool,
    cumulative: &mut veyra_layout::MeasurerStats,
) {
    let fixtures: Vec<(&str, String)> = vec![
        ("layout-100", article_markup(7)),
        ("layout-1000", article_markup(70)),
        ("layout-10000", article_markup(700)),
        ("layout-deep", gen_deep(200)),
        ("layout-wide", gen_blocks(1000)),
        ("layout-inline", gen_inline_words(5000)),
        ("layout-block", article_markup(450)),
        // M9: flex/grid-heavy pages.
        ("layout-flex100", gen_flex_items(100)),
        ("layout-grid10x10", gen_grid_10x10()),
        ("layout-flex-in-grid", gen_flex_in_grid()),
    ];
    let mut sub_cumulative = veyra_layout::SubStats::default();
    let mut tree_total_ms = 0.0f64;
    let mut seg_total_ms = 0.0f64;
    for (name, html) in &fixtures {
        bench_layout(name, html, profile, measurer, print_counters);
        if profile {
            // Same discipline as the measurer cumulative: the
            // per-fixture tables are reset per fixture, so the
            // cumulative is accumulated here, right after each
            // fixture's timed runs.
            sub_cumulative.add_assign(&veyra_layout::sub_stats());
            let phases = veyra_layout::phase_stats();
            tree_total_ms += phases.tree_build.millis();
            seg_total_ms += phases.inline_segmentation.millis();
        }
        if print_counters {
            cumulative.add_assign(&measurer.measurer_stats());
        }
    }
    if profile {
        println!("  sub-buckets cumulative (all layout fixtures, timed runs only):");
        print_sub_stats(&sub_cumulative, 70, tree_total_ms, seg_total_ms);
    }
}

/// Print the M14 measurer counters for the just-timed 7 runs:
/// resolve / face-parse / shape / metrics (calls + ms), and
/// their sum. The counters are plain `Cell<u64>` accumulations
/// inside the measurer, not phase timers — so they decompose the
/// Measurement phase without adding ~92k timer invocations.
/// M16 adds the word-cache line: hits / misses / hit rate /
/// whole-map clears. The hit rate is the PROOF the cache works
/// — a fast median with a low hit rate is not a pass.
/// M17 Fase 1 adds the resolve split lines: key-build /
/// lookup / residual, with shares of `resolve_nanos` (the
/// inflated total — the two extra `Instant`s add ~50 ns/call),
/// NOT of the counter sum. The residual is computed
/// (`resolve_nanos` − key − lookup), never assumed.
fn print_measurer_stats(stats: veyra_layout::MeasurerStats) {
    let total = stats.total_millis();
    let share = |millis: f64| {
        if total > 0.0 {
            millis / total * 100.0
        } else {
            0.0
        }
    };
    let millis = |nanos: u64| nanos as f64 / 1_000_000.0;
    println!("  measurer (7 runs):");
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}%",
        "resolve",
        stats.resolve_calls,
        millis(stats.resolve_nanos),
        share(millis(stats.resolve_nanos)),
    );
    let resolve_share = |nanos: u64| {
        if stats.resolve_nanos > 0 {
            nanos as f64 / stats.resolve_nanos as f64 * 100.0
        } else {
            0.0
        }
    };
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}% of resolve",
        "resolve-key",
        stats.resolve_key_calls,
        millis(stats.resolve_key_nanos),
        resolve_share(stats.resolve_key_nanos),
    );
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}% of resolve",
        "resolve-lookup",
        stats.resolve_lookup_calls,
        millis(stats.resolve_lookup_nanos),
        resolve_share(stats.resolve_lookup_nanos),
    );
    let resid = stats
        .resolve_nanos
        .saturating_sub(stats.resolve_key_nanos + stats.resolve_lookup_nanos);
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}% of resolve",
        "resolve-resid",
        stats.resolve_calls,
        millis(resid),
        resolve_share(resid),
    );
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}%",
        "face-parse",
        stats.face_parse_calls,
        millis(stats.face_parse_nanos),
        share(millis(stats.face_parse_nanos)),
    );
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}%",
        "shape",
        stats.shape_calls,
        millis(stats.shape_nanos),
        share(millis(stats.shape_nanos)),
    );
    println!(
        "    {:14} {:>6} calls  {:>8.2} ms total  {:>5.1}%",
        "metrics",
        stats.metrics_calls,
        millis(stats.metrics_nanos),
        share(millis(stats.metrics_nanos)),
    );
    let looked = stats.word_cache_hits + stats.word_cache_misses;
    let hit_rate = if looked > 0 {
        stats.word_cache_hits as f64 / looked as f64 * 100.0
    } else {
        0.0
    };
    println!(
        "    {:14} {:>6} hits / {:>6} misses  hit rate {:>5.1}%  clears {}",
        "word-cache",
        stats.word_cache_hits,
        stats.word_cache_misses,
        hit_rate,
        stats.word_cache_clears,
    );
    println!("    {:14} {:>8.2} ms total (sum of counters)", "sum", total);
}

/// M9: a wrapping flex row with 100 growing items.
fn gen_flex_items(n: usize) -> String {
    let mut out = String::from(
        "<body style=\"margin:0\"><div style=\"display:flex;flex-wrap:wrap;gap:8px;width:800px\">",
    );
    for i in 0..n {
        out.push_str(&format!(
            "<div style=\"flex:1 1 100px;max-width:150px;height:20px\">item {i}</div>"
        ));
    }
    out.push_str("</div></body>");
    out
}

/// M9: a 10x10 grid (100 cells) with mixed track sizes.
fn gen_grid_10x10() -> String {
    let mut out = String::from(
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(10, 1fr);grid-auto-rows:minmax(20px, auto);gap:4px;width:800px\">",
    );
    for i in 0..100 {
        out.push_str(&format!("<div style=\"height:20px\">cell {i}</div>"));
    }
    out.push_str("</div></body>");
    out
}

/// M9: nested flex-in-grid — a 3x3 grid whose cells each hold a
/// 4-item flex row.
fn gen_flex_in_grid() -> String {
    let mut out = String::from(
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(3, 1fr);gap:8px;width:800px\">",
    );
    for c in 0..9 {
        out.push_str("<div style=\"display:flex;gap:4px\">");
        for i in 0..4 {
            out.push_str(&format!("<div style=\"flex:1;height:16px\">c{c}i{i}</div>"));
        }
        out.push_str("</div>");
    }
    out.push_str("</div></body>");
    out
}

fn bench_paint(name: &str, html: &str) {
    use veyra_layout::{layout_document, FallbackMeasurer, LayoutSize};
    use veyra_paint::build_display_list;
    use veyra_style::{collect_author_stylesheets, StyleEngine};
    let doc = parse_document(html).document;
    let mut style_engine = StyleEngine::new();
    let (sheets, _ext) = collect_author_stylesheets(&doc);
    for sheet in sheets {
        style_engine.add_author_stylesheet(sheet);
    }
    let styles = style_engine.compute(&doc);
    let viewport = LayoutSize::new(800.0, 600.0);
    let measurer = FallbackMeasurer;
    let tree = layout_document(&doc, &styles, viewport, &measurer);
    let nodes = tree.element_count();
    // Display-list build (median of 7, after 3 warmups).
    for _ in 0..3 {
        let _ = build_display_list(&tree, &measurer);
    }
    let mut times = Vec::new();
    let mut items = 0usize;
    for _ in 0..7 {
        let started = Instant::now();
        let list = build_display_list(&tree, &measurer);
        times.push(started.elapsed());
        items = list.items.len();
    }
    let med = median(times);
    println!(
        "{name:14} paint-list   median {:>7.2} ms  {nodes} nodes  {items} items",
        med.as_secs_f64() * 1000.0,
    );
    // Rasterize (skia feature only). One rasterizer is reused
    // across iterations, as a shell would: fonts are resolved once
    // and cached, so this measures rasterization, not font loading.
    #[cfg(feature = "skia")]
    {
        use veyra_paint::{Rasterizer, TinySkiaRasterizer};
        let list = build_display_list(&tree, &measurer);
        let mut r = TinySkiaRasterizer::new();
        for _ in 0..3 {
            let _ = r.rasterize(&list);
        }
        let mut times = Vec::new();
        let mut bytes = 0usize;
        for _ in 0..7 {
            let started = Instant::now();
            let px = r.rasterize(&list);
            times.push(started.elapsed());
            bytes = px.rgba.len();
        }
        let med = median(times);
        println!(
            "{name:14} rasterize   median {:>7.2} ms  {bytes} bytes",
            med.as_secs_f64() * 1000.0,
        );
    }
}

fn run_paint_bench() {
    println!("paint benchmarks (display-list build + rasterize, median of 7)");
    bench_paint("paint-100", &article_markup(7));
    bench_paint("paint-1000", &article_markup(70));
    bench_paint("paint-10000", &article_markup(700));
    bench_paint("paint-inline", &gen_inline_words(5000));
    bench_paint("paint-block", &gen_blocks(1000));
}

fn gen_scroll_blocks(n: usize) -> String {
    // One scrollable 400x300 viewport holding n 20px blocks
    // (alternating colours so scrolling visibly moves content).
    let mut out = String::from(
        "<html><head></head><body style=\"margin:0\">\
         <div id=\"scroller\" style=\"width:400px;height:300px;overflow:hidden\">",
    );
    for i in 0..n {
        let color = if i % 2 == 0 { "red" } else { "blue" };
        out.push_str(&format!(
            "<div style=\"width:400px;height:20px;background-color:{color}\">row {i}</div>"
        ));
    }
    out.push_str("</div></body></html>");
    out
}

fn bench_composite(name: &str, html: &str) {
    use veyra_engine_api::{Config, Engine};
    let mut engine = Engine::new(Config::default());
    engine.load_html("bench", html);
    // Warmup: one full frame.
    let first = engine.composite_now();
    let layers = engine.compositor_stats().2;
    // Full frame per iteration: mark the compositor dirty (forces
    // layer rebuild + re-raster + blit), then composite.
    for _ in 0..3 {
        engine.mark_compositor_dirty();
        let _ = engine.composite_now();
    }
    let mut times = Vec::new();
    let mut rasterized = 0usize;
    for _ in 0..7 {
        engine.mark_compositor_dirty();
        let started = Instant::now();
        let out = engine.composite_now();
        times.push(started.elapsed());
        rasterized = out.rasterized_layers;
    }
    let med = median(times);
    println!(
        "{name:14} composite    median {:>7.2} ms  {layers} layers  {rasterized} rasterized",
        med.as_secs_f64() * 1000.0,
    );
    let _ = first;
}

fn bench_scroll(name: &str, html: &str) {
    use veyra_dom::traversal::get_elements_by_tag_name;
    use veyra_engine_api::{Config, Engine};
    let mut engine = Engine::new(Config::default());
    engine.load_html("bench", html);
    let _ = engine.composite_now();
    let doc = engine
        .browser()
        .active_tab()
        .document
        .as_ref()
        .unwrap()
        .root
        .clone();
    let scroller = get_elements_by_tag_name(&doc, "div")
        .into_iter()
        .find(|n| n.borrow().get_attribute("id") == Some("scroller"))
        .expect("scroller div in scroll bench doc");
    // Warmup scrolls.
    for i in 0..3 {
        let _ = engine.scroll_node(&scroller, 0.0, (i * 7 % 200) as f32);
        let _ = engine.composite_now();
    }
    let mut times = Vec::new();
    let mut rasterized = 0usize;
    for i in 0..7 {
        let _ = engine.scroll_node(&scroller, 0.0, (i * 37 % 200) as f32);
        let started = Instant::now();
        let out = engine.composite_now();
        times.push(started.elapsed());
        rasterized = out.rasterized_layers;
    }
    let med = median(times);
    println!(
        "{name:14} scroll-only  median {:>7.2} ms  {rasterized} rasterized (must be 0)",
        med.as_secs_f64() * 1000.0,
    );
}

fn bench_damage() {
    use veyra_engine_api::DamageTracker;
    use veyra_layout::{LayoutRect, LayoutSize};
    // 1,000 deterministic rects; time take_damage only (the
    // tracker is refilled before each timed run).
    let mut times = Vec::new();
    let mut out_len = 0usize;
    for _ in 0..3 {
        let mut d = DamageTracker::new(LayoutSize::new(800.0, 600.0));
        for i in 0..1000 {
            d.add_rect(LayoutRect::new(
                ((i * 37) % 800) as f32,
                ((i * 53) % 600) as f32,
                10.0,
                10.0,
            ));
        }
        let _ = d.take_damage();
    }
    for _ in 0..7 {
        let mut d = DamageTracker::new(LayoutSize::new(800.0, 600.0));
        for i in 0..1000 {
            d.add_rect(LayoutRect::new(
                ((i * 37) % 800) as f32,
                ((i * 53) % 600) as f32,
                10.0,
                10.0,
            ));
        }
        let started = Instant::now();
        let out = d.take_damage();
        times.push(started.elapsed());
        out_len = out.len();
    }
    let med = median(times);
    println!(
        "{:14} damage-1000  median {:>7.2} ms  {out_len} rect(s) after coalescing",
        "damage",
        med.as_secs_f64() * 1000.0,
    );
}

fn run_compositor_bench() {
    println!("compositor benchmarks (full frame = mark dirty + composite_now; scroll-only = scroll + composite_now; median of 7)");
    bench_composite("composite-100", &article_markup(7));
    bench_composite("composite-1000", &article_markup(70));
    bench_composite("composite-10000", &article_markup(700));
    bench_scroll("scroll-100", &gen_scroll_blocks(100));
    bench_scroll("scroll-1000", &gen_scroll_blocks(1000));
    bench_scroll("scroll-10000", &gen_scroll_blocks(10000));
    bench_damage();
}

/// Resource benchmarks (M8): median of 7, release, local server.
/// Page load with 10 subresources (1 stylesheet, 1 script, 8
/// images) cold (fresh engine per iteration) vs cache-warm (same
/// engine, HTTP + image cache warm); PNG/JPEG decode at 100×100
/// and 1000×1000; a same-origin `fetch()` round-trip; and an
/// external-script page vs the same page with an inline script.
/// All timings are local-loopback floors, not internet performance.
#[cfg(all(feature = "network", feature = "resources"))]
fn run_resource_bench() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;
    use veyra_engine_api::{decode_base64, decode_image, Config, Engine};

    let png_100 = decode_base64(PNG_100_B64).expect("bench PNG 100 fixture");
    let png_1000 = decode_base64(PNG_1000_B64).expect("bench PNG 1000 fixture");
    let jpeg_100 = decode_base64(JPEG_100_B64).expect("bench JPEG 100 fixture");
    let jpeg_1000 = decode_base64(JPEG_1000_B64).expect("bench JPEG 1000 fixture");

    // Tiny deterministic HTTP server on 127.0.0.1:0. Thread per
    // connection; keep-alive loop per connection; one write per
    // response with TCP_NODELAY (see run_net_bench).
    fn respond(stream: &mut TcpStream, path: &str, png: &[u8]) {
        let (status, headers, body): (&str, String, Vec<u8>) = match path {
            "/page.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<!DOCTYPE html><html><head><title>Bench</title><link rel=\"stylesheet\" href=\"/style.css\"><script src=\"/app.js\"></script></head><body style=\"margin:0\"><div id=\"t\">inline</div><img src=\"/img0.png\"><img src=\"/img1.png\"><img src=\"/img2.png\"><img src=\"/img3.png\"><img src=\"/img4.png\"><img src=\"/img5.png\"><img src=\"/img6.png\"><img src=\"/img7.png\"></body></html>".to_vec(),
            ),
            "/page-inline.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<!DOCTYPE html><html><head><title>Bench</title></head><body style=\"margin:0\"><div id=\"t\">inline</div><script>document.getElementById('t').textContent='ext';</script></body></html>".to_vec(),
            ),
            "/page-fetch.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<!DOCTYPE html><html><head><title>Bench</title></head><body style=\"margin:0\"><div id=\"t\">none</div><script>fetch('/data.json').then(function(r){return r.text();}).then(function(t){document.getElementById('t').textContent=t;});</script></body></html>".to_vec(),
            ),
            "/style.css" => (
                "200 OK",
                "content-type: text/css\r\ncache-control: max-age=60\r\n".to_string(),
                b"div{font-size:16px}".to_vec(),
            ),
            "/app.js" => (
                "200 OK",
                "content-type: text/javascript\r\ncache-control: max-age=60\r\n".to_string(),
                b"document.getElementById('t').textContent='ext';".to_vec(),
            ),
            "/data.json" => (
                "200 OK",
                "content-type: application/json\r\ncache-control: no-store\r\n".to_string(),
                b"{\"msg\":\"fetched\"}".to_vec(),
            ),
            p if p.starts_with("/img") && p.ends_with(".png") => (
                "200 OK",
                "content-type: image/png\r\ncache-control: max-age=60\r\n".to_string(),
                png.to_vec(),
            ),
            _ => ("404 Not Found", "content-type: text/html\r\n".to_string(), b"nope".to_vec()),
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
            body.len()
        );
        let mut out = resp.into_bytes();
        out.extend_from_slice(&body);
        let _ = stream.write_all(&out);
        let _ = stream.flush();
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bench server bind");
    let port = listener.local_addr().expect("bench server addr").port();
    let png_for_server = png_100.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_nodelay(true);
            let png = png_for_server.clone();
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]);
                            let path = text
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            respond(&mut stream, &path, &png);
                        }
                    }
                }
            });
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    println!("resource benchmarks (local server 127.0.0.1:{port}, median of 7 — a floor, not internet performance)");

    // Page load, cold: fresh engine (fresh client + caches) per run.
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut e = Engine::new(Config::default());
        let _ = e.navigate(&format!("{base}/page.html"));
    }
    for _ in 0..7 {
        let mut e = Engine::new(Config::default());
        let started = Instant::now();
        let _ = e.navigate(&format!("{base}/page.html"));
        times.push(started.elapsed());
    }
    let med = median(times);
    println!("{:14} page-cold     median {:>7.2} ms", "res", med.as_secs_f64() * 1000.0);

    // Page load, warm: one engine, HTTP cache + image cache warm.
    let mut engine = Engine::new(Config::default());
    for _ in 0..3 {
        let _ = engine.navigate(&format!("{base}/page.html"));
    }
    let mut times = Vec::new();
    for _ in 0..7 {
        let started = Instant::now();
        let _ = engine.navigate(&format!("{base}/page.html"));
        times.push(started.elapsed());
    }
    let med = median(times);
    println!("{:14} page-warm     median {:>7.2} ms", "res", med.as_secs_f64() * 1000.0);

    // Image decode (no network): the embedded fixtures.
    for (name, bytes, ct) in [
        ("png-decode-100", &png_100, "image/png"),
        ("png-decode-1000", &png_1000, "image/png"),
        ("jpeg-decode-100", &jpeg_100, "image/jpeg"),
        ("jpeg-decode-1000", &jpeg_1000, "image/jpeg"),
    ] {
        let mut times = Vec::new();
        for _ in 0..3 {
            let _ = decode_image(bytes, ct);
        }
        for _ in 0..7 {
            let started = Instant::now();
            let img = decode_image(bytes, ct).expect("bench fixture decodes");
            times.push(started.elapsed());
            let _ = img.width;
        }
        let med = median(times);
        println!(
            "{:14} {name:14} median {:>7.2} ms",
            "res",
            med.as_secs_f64() * 1000.0
        );
    }

    // Same-origin fetch() round-trip: fresh engine per run, the
    // page's async IIFE fetches /data.json and sets #t; tick_js
    // drains the promise jobs.
    let mut times = Vec::new();
    for _ in 0..3 {
        let mut e = Engine::new(Config::default());
        let _ = e.navigate(&format!("{base}/page-fetch.html"));
        let _ = e.tick_js(Instant::now());
    }
    for _ in 0..7 {
        let mut e = Engine::new(Config::default());
        let started = Instant::now();
        let _ = e.navigate(&format!("{base}/page-fetch.html"));
        let _ = e.tick_js(Instant::now());
        times.push(started.elapsed());
    }
    let med = median(times);
    println!("{:14} fetch-roundtrip median {:>7.2} ms", "res", med.as_secs_f64() * 1000.0);

    // External-script page vs inline-script page (cold).
    for (name, path) in [("page-external-js", "/page.html"), ("page-inline-js", "/page-inline.html")] {
        let mut times = Vec::new();
        for _ in 0..3 {
            let mut e = Engine::new(Config::default());
            let _ = e.navigate(&format!("{base}{path}"));
        }
        for _ in 0..7 {
            let mut e = Engine::new(Config::default());
            let started = Instant::now();
            let _ = e.navigate(&format!("{base}{path}"));
            times.push(started.elapsed());
        }
        let med = median(times);
        println!("{:14} {name:14} median {:>7.2} ms", "res", med.as_secs_f64() * 1000.0);
    }
}

/// M72: goto-latency bench — the per-phase cost of
/// `Engine::navigate` on local fixtures (no external network),
/// median of 7, release AND debug (the `veyra bench` header
/// already prints the build profile). Three fixtures:
/// `wiki` (~9.2k styled elements with an inline sheet — the
/// M69 Wikipedia scale, generated, not copied), `heavy-sub`
/// (1 external sheet + 1 external script + 20 images — the
/// cap-6 batch path), `heavy-js` (one inline script doing a
/// deterministic numeric loop + a DOM write). Cold = fresh
/// engine per run; warm = one engine, caches warm (heavy-sub
/// only — the wiki fixture has no cacheable subresources).
/// Each run reads `Engine::navigation_timings()` for the phase
/// split; `other` is the per-sample residual (wall total minus
/// the recorded phases: DCL firing, network-log record-keeping,
/// `resolve_input`); `decode` is `images_total - batch2`
/// (decode + cache + image-state records, derived). The
/// `setup` phase (`setup_js_for`: new `BoaRuntime` + old-runtime
/// release + `force_collect`) was added after the first debug
/// run showed the warm `other` bucket at ~294 ms — an
/// unexplained bucket that size would defeat the milestone,
/// so the phase list grew by one, documented here. Layout and paint do NOT run inside
/// `navigate()` — the `layout-1st` / `composite-1st` rows time
/// the first on-demand call after a cold wiki navigate
/// instead (composite reuses the cached layout, so it is
/// paint + composite only).
#[cfg(all(feature = "network", feature = "js", feature = "resources"))]
fn run_goto_bench() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;
    use veyra_engine_api::{decode_base64, Config, Engine, NavigationTimings};

    fn wiki_markup(repeat: usize) -> String {
        let mut out = String::from(
            "<!DOCTYPE html><html><head><title>Wiki-scale</title><style>\
            article{margin:8px} h2{font-size:20px} p{line-height:1.5} \
            a{color:#00f} ul{margin:4px} li{padding:2px} b{font-weight:700} \
            </style></head><body>",
        );
        for i in 0..repeat {
            out.push_str(&format!(
                "<article><h2>Heading {i}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>"
            ));
        }
        out.push_str("</body></html>");
        out
    }

    let png_100 = decode_base64(PNG_100_B64).expect("bench PNG 100 fixture");
    let wiki = wiki_markup(1150);
    let wiki_nodes = node_count(&parse_document(&wiki).document.root);
    let heavy_sub = format!(
        "<!DOCTYPE html><html><head><title>Heavy-sub</title><link rel=\"stylesheet\" href=\"/style.css\"><script src=\"/app.js\"></script></head><body style=\"margin:0\"><div id=\"t\">inline</div>{}</body></html>",
        (0..20)
            .map(|i| format!("<img src=\"/img{i}.png\">"))
            .collect::<Vec<_>>()
            .join("")
    );
    let heavy_js = "<!DOCTYPE html><html><head><title>Heavy-js</title></head><body style=\"margin:0\"><div id=\"t\">none</div><script>let x=0; for (let i=0;i<500000;i++) { x += i % 7; } document.getElementById('t').textContent = 'n' + x;</script></body></html>"
        .to_string();

    // Same tiny deterministic HTTP server shape as
    // `run_resource_bench`: thread per connection, keep-alive
    // loop, one write per response, TCP_NODELAY. Documents are
    // `no-store`; sheets/scripts/images are `max-age=60`, so
    // the warm runs measure the cache-hit path.
    fn respond(
        stream: &mut TcpStream,
        path: &str,
        wiki: &str,
        heavy_sub: &str,
        heavy_js: &str,
        png: &[u8],
    ) {
        let (status, headers, body): (&str, String, Vec<u8>) = match path {
            "/wiki.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                wiki.as_bytes().to_vec(),
            ),
            "/heavy-sub.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                heavy_sub.as_bytes().to_vec(),
            ),
            "/heavy-js.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                heavy_js.as_bytes().to_vec(),
            ),
            "/style.css" => (
                "200 OK",
                "content-type: text/css\r\ncache-control: max-age=60\r\n".to_string(),
                b"div{font-size:16px} img{width:100px;height:100px}".to_vec(),
            ),
            "/app.js" => (
                "200 OK",
                "content-type: text/javascript\r\ncache-control: max-age=60\r\n".to_string(),
                b"document.getElementById('t').textContent='ext';".to_vec(),
            ),
            p if p.starts_with("/img") && p.ends_with(".png") => (
                "200 OK",
                "content-type: image/png\r\ncache-control: max-age=60\r\n".to_string(),
                png.to_vec(),
            ),
            _ => (
                "404 Not Found",
                "content-type: text/html\r\n".to_string(),
                b"nope".to_vec(),
            ),
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
            body.len()
        );
        let mut out = resp.into_bytes();
        out.extend_from_slice(&body);
        let _ = stream.write_all(&out);
        let _ = stream.flush();
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bench server bind");
    let port = listener.local_addr().expect("bench server addr").port();
    let (srv_wiki, srv_sub, srv_js, srv_png) = (
        wiki.clone(),
        heavy_sub.clone(),
        heavy_js.clone(),
        png_100.clone(),
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_nodelay(true);
            let (wiki, heavy_sub, heavy_js, png) = (
                srv_wiki.clone(),
                srv_sub.clone(),
                srv_js.clone(),
                srv_png.clone(),
            );
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]);
                            let path = text
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            respond(&mut stream, &path, &wiki, &heavy_sub, &heavy_js, &png);
                        }
                    }
                }
            });
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    // Styled-element count of the wiki fixture, measured once
    // (not assumed from the generator).
    let mut probe = Engine::new(Config::default());
    let _ = probe.navigate(&format!("{base}/wiki.html"));
    let wiki_styled = probe.computed_styles().len();
    println!(
        "goto benchmarks (local server 127.0.0.1:{port}, median of 7 — wiki fixture: {wiki_nodes} nodes, {wiki_styled} styled; no external network)"
    );

    fn goto_samples(
        base: &str,
        path: &str,
        warm: bool,
    ) -> (Vec<Duration>, Vec<NavigationTimings>) {
        let mut totals = Vec::new();
        let mut timings = Vec::new();
        if warm {
            let mut e = Engine::new(Config::default());
            for _ in 0..3 {
                let _ = e.navigate(&format!("{base}{path}"));
            }
            for _ in 0..7 {
                let started = Instant::now();
                e.navigate(&format!("{base}{path}"))
                    .expect("goto fixture navigates");
                totals.push(started.elapsed());
                timings.push(e.navigation_timings().expect("goto timings recorded"));
            }
        } else {
            for _ in 0..3 {
                let mut e = Engine::new(Config::default());
                let _ = e.navigate(&format!("{base}{path}"));
            }
            for _ in 0..7 {
                let mut e = Engine::new(Config::default());
                let started = Instant::now();
                e.navigate(&format!("{base}{path}"))
                    .expect("goto fixture navigates");
                totals.push(started.elapsed());
                timings.push(e.navigation_timings().expect("goto timings recorded"));
            }
        }
        (totals, timings)
    }

    fn print_goto_row(name: &str, label: &str, vals: &[Duration]) {
        let med = median(vals.to_vec());
        let min = vals.iter().min().copied().unwrap_or(Duration::ZERO);
        let max = vals.iter().max().copied().unwrap_or(Duration::ZERO);
        println!(
            "goto {:22} {:10} median {:>7.2} ms  min {:>7.2}  max {:>7.2}",
            name,
            label,
            med.as_secs_f64() * 1000.0,
            min.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
        );
    }

    fn print_goto_table(name: &str, totals: &[Duration], timings: &[NavigationTimings]) {
        print_goto_row(name, "total", totals);
        let phase =
            |f: fn(&NavigationTimings) -> Duration| -> Vec<Duration> {
                timings.iter().map(f).collect()
            };
        print_goto_row(name, "fetch", &phase(|t| t.document_fetch));
        print_goto_row(name, "parse", &phase(|t| t.parse));
        print_goto_row(name, "setup", &phase(|t| t.setup_js));
        print_goto_row(name, "style", &phase(|t| t.style));
        print_goto_row(name, "subres1", &phase(|t| t.subresource_batch1));
        print_goto_row(name, "join", &phase(|t| t.preload_join));
        print_goto_row(name, "subres2", &phase(|t| t.subresource_batch2));
        print_goto_row(name, "images", &phase(|t| t.images_total));
        print_goto_row(name, "js", &phase(|t| t.js));
        let other: Vec<Duration> = totals
            .iter()
            .zip(timings.iter())
            .map(|(total, t)| {
                let sum = t.document_fetch
                    + t.parse
                    + t.setup_js
                    + t.style
                    + t.subresource_batch1
                    + t.preload_join
                    + t.images_total
                    + t.js;
                total.saturating_sub(sum)
            })
            .collect();
        print_goto_row(name, "other", &other);
        let decode: Vec<Duration> = timings
            .iter()
            .map(|t| t.images_total.saturating_sub(t.subresource_batch2))
            .collect();
        print_goto_row(name, "decode", &decode);
    }

    let (totals, timings) = goto_samples(&base, "/wiki.html", false);
    print_goto_table("wiki-scale cold", &totals, &timings);
    let (totals, timings) = goto_samples(&base, "/heavy-sub.html", false);
    print_goto_table("heavy-sub cold", &totals, &timings);
    let (totals, timings) = goto_samples(&base, "/heavy-sub.html", true);
    print_goto_table("heavy-sub warm", &totals, &timings);
    let (totals, timings) = goto_samples(&base, "/heavy-js.html", false);
    print_goto_table("heavy-js cold", &totals, &timings);

    // First on-demand layout + composite after a cold wiki
    // navigate (7 fresh engines — the first call is the sample).
    let mut layout_times = Vec::new();
    let mut composite_times = Vec::new();
    for _ in 0..7 {
        let mut e = Engine::new(Config::default());
        let _ = e.navigate(&format!("{base}/wiki.html"));
        let started = Instant::now();
        let _ = e.layout_metrics();
        layout_times.push(started.elapsed());
        let started = Instant::now();
        let _ = e.composite_now();
        composite_times.push(started.elapsed());
    }
    print_goto_row("wiki-scale", "layout-1st", &layout_times);
    print_goto_row("wiki-scale", "composite-1st", &composite_times);
}

/// Module benchmarks (M10): median of 7, release, local server.
/// The 10-module graph is a chain (m0 imports m1 … m9); the
/// module-page-vs-classic-page pair does the same DOM work (10
/// scripts incrementing a counter) once as inline modules and once
/// as inline classic scripts. Cold engine per run (fresh client +
/// caches), so the numbers include fetch + parse + link + evaluate.
#[cfg(all(feature = "js", feature = "network", feature = "resources"))]
fn run_module_bench() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;
    use veyra_engine_api::{Config, Engine};

    fn respond(stream: &mut TcpStream, path: &str) {
        let (status, headers, body): (&str, String, Vec<u8>) = match path {
            "/mod-page.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<!DOCTYPE html><html><head><title>Bench</title><script type=\"module\" src=\"/m0.js\"></script></head><body style=\"margin:0\"><div id=\"t\">none</div></body></html>".to_vec(),
            ),
            "/tla-page.html" => (
                "200 OK",
                "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                b"<!DOCTYPE html><html><head><title>Bench</title></head><body style=\"margin:0\"><div id=\"t\">none</div><script type=\"module\">await Promise.resolve(5); document.getElementById('t').textContent = 'tla';</script></body></html>".to_vec(),
            ),
            "/module-page.html" => {
                let mut html = String::from("<!DOCTYPE html><html><head><title>Bench</title></head><body style=\"margin:0\"><div id=\"t\">none</div>");
                for i in 0..10 {
                    html.push_str(&format!("<script type=\"module\">window.__b = (window.__b || 0) + {i}; document.getElementById('t').textContent = 'n' + window.__b;</script>"));
                }
                html.push_str("</body></html>");
                (
                    "200 OK",
                    "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                    html.into_bytes(),
                )
            }
            "/classic-page.html" => {
                let mut html = String::from("<!DOCTYPE html><html><head><title>Bench</title></head><body style=\"margin:0\"><div id=\"t\">none</div>");
                for i in 0..10 {
                    html.push_str(&format!("<script>window.__b = (window.__b || 0) + {i}; document.getElementById('t').textContent = 'n' + window.__b;</script>"));
                }
                html.push_str("</body></html>");
                (
                    "200 OK",
                    "content-type: text/html\r\ncache-control: no-store\r\n".to_string(),
                    html.into_bytes(),
                )
            }
            p if p.starts_with("/m") && p.ends_with(".js") => {
                let n: usize = p[2..p.len() - 3].parse().unwrap_or(99);
                let body = if n >= 9 {
                    "export const v9 = 9;".to_string()
                } else {
                    format!(
                        "import {{ v{} }} from './m{}.js'; export const v{} = v{} + 1; document.getElementById('t').textContent = 'v' + v{};",
                        n + 1,
                        n + 1,
                        n,
                        n + 1,
                        n
                    )
                };
                (
                    "200 OK",
                    "content-type: text/javascript\r\ncache-control: max-age=60\r\n".to_string(),
                    body.into_bytes(),
                )
            }
            _ => (
                "404 Not Found",
                "content-type: text/html\r\n".to_string(),
                b"nope".to_vec(),
            ),
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
            body.len()
        );
        let mut out = resp.into_bytes();
        out.extend_from_slice(&body);
        let _ = stream.write_all(&out);
        let _ = stream.flush();
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bench server bind");
    let port = listener.local_addr().expect("bench server addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_nodelay(true);
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]);
                            let path = text
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            respond(&mut stream, &path);
                        }
                    }
                }
            });
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    println!("module benchmarks (local server 127.0.0.1:{port}, median of 7 — a floor, not internet performance)");

    for (name, path) in [
        ("graph-10", "/mod-page.html"),
        ("module-tla", "/tla-page.html"),
        ("page-module", "/module-page.html"),
        ("page-classic", "/classic-page.html"),
    ] {
        let mut times = Vec::new();
        for _ in 0..3 {
            let mut e = Engine::new(Config::default());
            let _ = e.navigate(&format!("{base}{path}"));
        }
        for _ in 0..7 {
            let mut e = Engine::new(Config::default());
            let started = Instant::now();
            let _ = e.navigate(&format!("{base}{path}"));
            times.push(started.elapsed());
        }
        let med = median(times);
        println!(
            "{:14} {name:14} median {:>7.2} ms",
            "mod",
            med.as_secs_f64() * 1000.0
        );
    }
}

/// Embedded image fixtures for the resource benches (M8):
/// gradient PNG/JPEG at 100×100 and 1000×1000, generated once
/// with the `image` crate (see `docs/RESOURCE_EVALUATION.md`) and
/// embedded as base64 so the bench needs no fixture files and no
/// extra dependency. Decoded at bench start with the resource
/// crate's own strict base64 decoder.
const PNG_100_B64: &str = include_str!("bench_fixtures/png_100.b64");
const PNG_1000_B64: &str = include_str!("bench_fixtures/png_1000.b64");
const JPEG_100_B64: &str = include_str!("bench_fixtures/jpeg_100.b64");
const JPEG_1000_B64: &str = include_str!("bench_fixtures/jpeg_1000.b64");

/// M73: profile `StyleEngine::compute` on wiki-scale into the
/// plan §3.1 buckets, plus a matching-cost scaling curve over
/// rule count. Measurement only; runs only with the
/// `style-profiling` feature (the engine timers are cfg-gated
/// and OFF by default).
///
/// Method:
/// - Anchor: the M72 `wiki_markup(1150)` fixture (9,205 styled,
///   7-rule sheet), timed via `compute_node` (full pass every
///   call, no `compute` cache — the M70 probe pattern). Median
///   of 7, release profile.
/// - Buckets (i+ii) come from the engine timers; bucket (i)
///   matching is split out by a bench-side replay (same compiled
///   rules + index, fresh `MatchContext`, one timer for the whole
///   loop — no per-rule timers in the hot path), and (ii) is
///   collect − matching. (viii) remainder = wall − buckets.
/// - Scaling: four generated series (A tag-flood, B
///   class-scoped, C mixed, D mixed-grouped) × rule counts 7 / 100 / 500 / 2000
///   on a classed wiki DOM.
#[cfg(feature = "style-profiling")]
fn run_style_profile_bench() {
    use veyra_css::{Stylesheet, Viewport};
    use veyra_dom::descendants_inclusive;
    use veyra_style::{
        collect_author_stylesheets, compile_sheets, matches_selector_list_ctx,
        reset_style_profile, take_style_profile, user_agent_stylesheet, CompiledRule,
        MatchContext, Origin, RuleIndex, StyleEngine, StyleProfile,
    };

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }
    fn pct(x: Duration, total: Duration) -> f64 {
        if total.is_zero() {
            0.0
        } else {
            x.as_secs_f64() / total.as_secs_f64() * 100.0
        }
    }
    fn med_duration(xs: Vec<Duration>) -> Duration {
        median(xs)
    }

    fn wiki_markup(repeat: usize) -> String {
        wiki_markup_text(repeat, 0)
    }

    // M78 probe: same shape and sheet as `wiki_markup`, but the
    // heading text is offset — a DIFFERENT document (different
    // pointers) with identical style inputs. Text never affects
    // style, so any key/identity difference between the two docs
    // is a real finding, not a text artifact.
    fn wiki_markup_text(repeat: usize, offset: usize) -> String {
        // Byte-identical to the M72 goto-bench fixture (same 7-rule
        // sheet, same element shape) so the anchor is comparable.
        let mut out = String::from(
            "<!DOCTYPE html><html><head><title>Wiki-scale</title><style>\
            article{margin:8px} h2{font-size:20px} p{line-height:1.5} \
            a{color:#00f} ul{margin:4px} li{padding:2px} b{font-weight:700} \
            </style></head><body>",
        );
        for i in 0..repeat {
            out.push_str(&format!(
                "<article><h2>Heading {}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>",
                i + offset
            ));
        }
        out.push_str("</body></html>");
        out
    }

    // Same shape, but articles carry class c{i%100}, paragraphs
    // d{i%50}, every 100th article id a{i} — the class/id pools
    // the scaling series target. No <style>: sheets come from
    // the bench.
    fn wiki_markup_classed(repeat: usize) -> String {
        wiki_markup_classed_text(repeat, 0)
    }

    // M78 probe: same as `wiki_markup_classed` with offset heading
    // text — a different document with identical style inputs.
    fn wiki_markup_classed_text(repeat: usize, offset: usize) -> String {
        let mut out = String::from(
            "<!DOCTYPE html><html><head><title>Wiki-classed</title></head><body>",
        );
        for i in 0..repeat {
            let id = if i % 100 == 0 {
                format!(" id=\"a{i}\"")
            } else {
                String::new()
            };
            out.push_str(&format!(
                "<article{id} class=\"c{}\"><h2>Heading {}</h2><p class=\"d{}\">Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>",
                i % 100,
                i + offset,
                i % 50
            ));
        }
        out.push_str("</body></html>");
        out
    }

    /// Replay the matching phase (bucket i) outside the engine:
    /// same compiled rules + index, fresh `MatchContext` per run
    /// (the sibling cache builds lazily per parent, exactly like
    /// the real pass), one timer for the whole element loop.
    /// Returns (median matching time, candidates, matched rules).
    fn replay_matching(
        nodes: &[veyra_dom::NodeRef],
        compiled: &[CompiledRule],
        index: &RuleIndex,
    ) -> (Duration, u64, u64) {
        let mut times = Vec::new();
        let (mut cand_total, mut matched_total) = (0u64, 0u64);
        for _ in 0..7 {
            let mut ctx = MatchContext::new();
            let (mut cand, mut matched) = (0u64, 0u64);
            let t0 = Instant::now();
            for node in nodes {
                if !node.borrow().is_element() {
                    continue;
                }
                for &i in &index.candidates(node) {
                    cand += 1;
                    if matches_selector_list_ctx(node, &compiled[i].selectors, &mut ctx) {
                        matched += 1;
                    }
                }
            }
            times.push(t0.elapsed());
            cand_total = cand;
            matched_total = matched;
        }
        (med_duration(times), cand_total, matched_total)
    }

    /// One timed `compute_node` pass (median of 7) on `doc` with
    /// `engine`; returns (median wall, median profile).
    fn timed_pass(
        engine: &mut StyleEngine,
        doc: &veyra_dom::Document,
        target: &veyra_dom::NodeRef,
    ) -> (Duration, StyleProfile) {
        let mut walls = Vec::new();
        let mut profs = Vec::new();
        for _ in 0..7 {
            reset_style_profile();
            let t0 = Instant::now();
            let _ = engine.compute_node(doc, target);
            walls.push(t0.elapsed());
            profs.push(take_style_profile());
        }
        let wall = med_duration(walls);
        let med = |f: fn(&StyleProfile) -> Duration| -> Duration {
            med_duration(profs.iter().map(f).collect())
        };
        let mut p = StyleProfile::default();
        p.elements = profs[0].elements;
        p.inline = med(|p| p.inline);
        p.collect = med(|p| p.collect);
        p.winners = med(|p| p.winners);
        p.all_props = med(|p| p.all_props);
        p.identity = med(|p| p.identity);
        p.intern = med(|p| p.intern);
        p.drop_fresh = med(|p| p.drop_fresh);
        p.customs = med(|p| p.customs);
        p.walk = med(|p| p.walk);
        p.plumbing = med(|p| p.plumbing);
        // Counts are deterministic across passes; any run works.
        p.decls_cloned = profs[0].decls_cloned;
        p.winners_count = profs[0].winners_count;
        p.intern_hits = profs[0].intern_hits;
        p.intern_misses = profs[0].intern_misses;
        p.intern_collisions = profs[0].intern_collisions;
        p.sharing_hits = profs[0].sharing_hits;
        p.customs_defined = profs[0].customs_defined;
        p.inline_present = profs[0].inline_present;
        (wall, p)
    }

    // --- calibration --------------------------------------------------
    // Cost of one `Instant::now()` call, so the per-bucket timer
    // overhead can be bounded. A tight loop of 1M calls; loop
    // overhead (~1 ns) is negligible next to the clock call.
    // One pair (start + stop) costs 2 calls; under the chained
    // scheme (M93 (B)) the code makes single READS, one per
    // bucket boundary, at ~1 call each — see the overhead lines
    // at the end of the anchor section.
    let pair_cost = {
        let n = 1_000_000u32;
        let t0 = Instant::now();
        for _ in 0..n {
            let _ = Instant::now();
        }
        (t0.elapsed() / n) * 2 // one pair = start + stop
    };
    println!(
        "style-profile calibration: Instant pair = {} ns (1,000,000 calls)",
        pair_cost.as_nanos()
    );

    // --- anchor: wiki-scale, 7-rule sheet -----------------------------
    let wiki = wiki_markup(1150);
    let doc = parse_document(&wiki).document;
    let mut engine = StyleEngine::new();
    let (author_sheets, _ext) = collect_author_stylesheets(&doc);
    for sheet in &author_sheets {
        engine.add_author_stylesheet(sheet.clone());
    }
    // Styled count, measured once (not assumed).
    let styled = engine.compute(&doc).len();
    // compute_node needs any element as its target (the wiki
    // fixture has no <div>: article/h2/p/b/a/ul/li only).
    let articles = doc.get_elements_by_tag_name("article");
    let target = articles[0].clone();
    // Warm: compiles the rules; not timed.
    let _ = engine.compute_node(&doc, &target);
    let (wall, p) = timed_pass(&mut engine, &doc, &target);
    let anchor_wall = wall;
    let mut all_sheets = vec![(user_agent_stylesheet(), Origin::UserAgent)];
    for s in &author_sheets {
        all_sheets.push((s.clone(), Origin::Author));
    }
    let compiled = compile_sheets(&all_sheets, &Viewport::default());
    let index = RuleIndex::new(&compiled);
    let nodes = descendants_inclusive(&doc.root);
    let (matching, cand, matched) = replay_matching(&nodes, &compiled, &index);
    let clone_push = p.collect.saturating_sub(matching);
    let sum = p.buckets_sum();
    let remainder = wall.saturating_sub(sum);
    let el = p.elements as f64;
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "style-profile wiki-scale: {styled} styled, median of 7, {build} build (M72 anchor: 115.59 builder / 112.59 parent, release)"
    );
    println!("  wall             {:>8.2} ms", ms(wall));
    println!(
        "  (vii) inline     {:>8.2} ms  {:>5.1}%  ({} elements with a style attribute)",
        ms(p.inline),
        pct(p.inline, wall),
        p.inline_present
    );
    println!(
        "  (i+ii) collect   {:>8.2} ms  {:>5.1}%  ({:.1} candidates/element, {:.1} matched/element, {:.1} decls/element)",
        ms(p.collect),
        pct(p.collect, wall),
        cand as f64 / el,
        matched as f64 / el,
        p.decls_cloned as f64 / el
    );
    println!(
        "  (i) matching     {:>8.2} ms  {:>5.1}%  (replay)",
        ms(matching),
        pct(matching, wall)
    );
    println!(
        "  (ii) clone/push  {:>8.2} ms  {:>5.1}%  (collect - matching)",
        ms(clone_push),
        pct(clone_push, wall)
    );
    println!(
        "  (iii) winners    {:>8.2} ms  {:>5.1}%  ({:.1} winners/element)",
        ms(p.winners),
        pct(p.winners, wall),
        p.winners_count as f64 / el
    );
    println!(
        "  (iv) all_props   {:>8.2} ms  {:>5.1}%  (72-property fill + var())",
        ms(p.all_props),
        pct(p.all_props, wall)
    );
    println!(
        "  (v-a) identity   {:>8.2} ms  {:>5.1}%  (winner-identity hash: winners + raw_custom + parent identity)",
        ms(p.identity),
        pct(p.identity, wall)
    );
    println!(
        "  (v-b) intern     {:>8.2} ms  {:>5.1}%  (hits={} misses={} collisions={} sharing={})",
        ms(p.intern),
        pct(p.intern, wall),
        p.intern_hits,
        p.intern_misses,
        p.intern_collisions,
        p.sharing_hits
    );
    println!(
        "  (v-c) fresh-drop {:>8.2} ms  {:>5.1}%  (dropping the fresh winner vecs on {} winner hits)",
        ms(p.drop_fresh),
        pct(p.drop_fresh, wall),
        p.intern_hits
    );
    println!(
        "  (vi) customs     {:>8.2} ms  {:>5.1}%  ({} elements define customs)",
        ms(p.customs),
        pct(p.customs, wall),
        p.customs_defined
    );
    println!(
        "  (viii-a) walk    {:>8.2} ms  {:>5.1}%  (descendants walk, once per pass)",
        ms(p.walk),
        pct(p.walk, wall)
    );
    println!(
        "  (viii-b) plumbing{:>8.2} ms  {:>5.1}%  (parent lookup + by_ptr insert + entries push)",
        ms(p.plumbing),
        pct(p.plumbing, wall)
    );
    println!(
        "  sum buckets      {:>8.2} ms  {:>5.1}%",
        ms(sum),
        pct(sum, wall)
    );
    println!(
        "  (viii) remainder {:>8.2} ms  {:>5.1}%  (wall - sum: loop scaffolding, is_element checks)",
        ms(remainder),
        pct(remainder, wall)
    );
    // Timer overhead (M93): the chained scheme makes clock
    // READS, not pairs — one chain per element, open + one
    // stamp per bucket. A winner hit pays 9 reads (open + 8
    // stamps), a miss/collision 11 reads (open + 10 stamps),
    // a sharing hit 2 reads (open + plumb1 stamp), plus the
    // walk pair's 2 reads. One read costs pair_cost/2 (the
    // calibration measures a pair = 2 calls). The reads-based
    // overhead is the true timer cost of the current code; the
    // corrected wall is wall minus that. (M94: the old-formula
    // line printed here in M93 for one milestone of
    // comparability is deleted; the M74–M92 series was restated
    // under the new formula in the M93 eval §6.)
    let reads = 9 * p.intern_hits as u32
        + 11 * (p.intern_misses as u32 + p.intern_collisions as u32)
        + 2 * p.sharing_hits as u32
        + 2;
    let overhead = pair_cost * reads / 2;
    println!(
        "  timer overhead (new formula) ≈ {:.2} ms ({:.1}% of wall; {} clock reads: 9 reads/hit x {} hits + 11 reads/miss-or-collision x {} + 2 reads/sharing-hit x {} + 2 walk reads, {} ns/read — inside the buckets above, NOT added to them)",
        ms(overhead),
        pct(overhead, wall),
        reads,
        p.intern_hits,
        p.intern_misses + p.intern_collisions,
        p.sharing_hits,
        pair_cost.as_nanos() / 2
    );

    // --- scaling curve ------------------------------------------------
    // Series A (tag-flood): N rules `p { color }` — every <p>
    // takes all N as candidates (by_tag bucket, no scoping).
    // Series B (class-scoped): N rules `.c{j%100} { color }` —
    // each article takes N/100 as candidates (the index working).
    // Series C (mixed): N rules cycling tag / class / descendant
    // / id — the closest shape to a real page's sheet.
    // Series D (mixed, grouped): the SAME multiset as C, but
    // emitted grouped by specificity (all tag, then descendant,
    // then class, then id) so the declaration stream reaching
    // the cascade sort is pre-sorted — tests whether the C-vs-A
    // winners gap is driftsort adaptivity (Rust's sort is
    // adaptive: pre-sorted input is O(n)).
    fn series_css(series: char, n: usize) -> String {
        // (sort-key, rule text); the key is the cascade-sort
        // order rank of the rule's specificity: tag (0,0,1) = 0,
        // descendant (0,0,2) = 1, class (0,1,0) = 2, id = 3.
        let mut rules: Vec<(u8, String)> = Vec::new();
        for j in 0..n {
            let color = 0x100000 + (j * 37) % 0xEFFFFF;
            match series {
                'A' => rules.push((
                    0,
                    format!("p {{ color: #{color:06x}; }}\n"),
                )),
                'B' => rules.push((
                    2,
                    format!(".c{} {{ color: #{color:06x}; }}\n", j % 100),
                )),
                'C' | 'D' => match j % 4 {
                    0 => rules.push((
                        0,
                        format!("p {{ color: #{color:06x}; }}\n"),
                    )),
                    1 => rules.push((
                        2,
                        format!(".c{} {{ color: #{color:06x}; }}\n", j % 100),
                    )),
                    2 => rules.push((
                        1,
                        format!("article p {{ color: #{color:06x}; }}\n"),
                    )),
                    _ => rules.push((
                        3,
                        format!("#a{j} {{ color: #{color:06x}; }}\n"),
                    )),
                },
                _ => unreachable!(),
            }
        }
        if series == 'D' {
            // Stable: same relative order inside each group as C.
            rules.sort_by_key(|(k, _)| *k);
        }
        rules.into_iter().map(|(_, s)| s).collect()
    }

    let classed = wiki_markup_classed(1150);
    let cdoc = parse_document(&classed).document;
    let cstyled = {
        let mut e = StyleEngine::new();
        e.compute(&cdoc).len()
    };
    let cnodes = descendants_inclusive(&cdoc.root);
    println!("style-profile scaling: classed DOM {cstyled} styled, median of 7, {build} build");
    println!("  series  rules  wall ms  matching ms  match/elem us  cand/elem  matched/elem  collect ms  winners ms  all_props ms");
    for series in ['A', 'B', 'C', 'D'] {
        for &n in &[7usize, 100, 500, 2000] {
            let css = series_css(series, n);
            let sheet = Stylesheet::parse(&css);
            let mut engine = StyleEngine::new();
            engine.add_author_stylesheet(sheet.clone());
            let carticles = cdoc.get_elements_by_tag_name("article");
            let target = carticles[0].clone();
            let _ = engine.compute_node(&cdoc, &target);
            let (wall, p) = timed_pass(&mut engine, &cdoc, &target);
            let all = vec![
                (user_agent_stylesheet(), Origin::UserAgent),
                (sheet, Origin::Author),
            ];
            let compiled = compile_sheets(&all, &Viewport::default());
            let n_rules = compiled.len();
            let index = RuleIndex::new(&compiled);
            let (matching, cand, matched) = replay_matching(&cnodes, &compiled, &index);
            let el = p.elements as f64;
            println!(
                "  {} {:>6} {:>8.2} {:>10.2} {:>12.2} {:>9.1} {:>12.1} {:>10.2} {:>10.2} {:>12.2}",
                series,
                n_rules,
                ms(wall),
                ms(matching),
                matching.as_secs_f64() * 1e6 / el,
                cand as f64 / el,
                matched as f64 / el,
                ms(p.collect),
                ms(p.winners),
                ms(p.all_props)
            );
        }
    }

    // --- M78: sharing cache, cold vs warm (production path) --------
    // Gate 1 (after implementation): the second document's wall
    // must fall >= 20% vs the same document computed cold, with
    // collect + winners + identity reduced accordingly on doc B;
    // the cold wall must stay within noise of this run's anchor
    // wall (the cache must not tax the cold path — the key cost
    // is paid on every element). Measured through
    // `StyleEngine::compute` — the production path — NOT through
    // `compute_node` (which deliberately opts out of sharing, so
    // the anchor/scaling walls above stay cold-comparable).
    // Cold: median of 7 runs, each on a FRESH engine (empty
    // cache; `compute_node` first warms compilation without
    // touching the cache). Warm: one engine, warm-up pair (A
    // then B), then 7 runs alternating A/B starting with A
    // (each misses the whole-map cache — different document
    // pointer — and runs `compute_map` with the sharing cache
    // warm from the other document).
    fn med_bucket(profs: &[StyleProfile], f: fn(&StyleProfile) -> Duration) -> Duration {
        med_duration(profs.iter().map(f).collect())
    }

    fn compute_pair(
        doc_a: &veyra_dom::Document,
        doc_b: &veyra_dom::Document,
        sheets: &[Stylesheet],
    ) -> (Duration, StyleProfile, Duration, StyleProfile) {
        let fresh = || {
            let mut e = StyleEngine::new();
            for s in sheets {
                e.add_author_stylesheet(s.clone());
            }
            e
        };
        let target_a = doc_a.get_elements_by_tag_name("article")[0].clone();
        // Cold: fresh engine per run.
        let mut cold_walls = Vec::new();
        let mut cold_profs = Vec::new();
        for _ in 0..7 {
            let mut e = fresh();
            let _ = e.compute_node(doc_a, &target_a); // warm: compiles only
            reset_style_profile();
            let t0 = Instant::now();
            let _ = e.compute(doc_a);
            cold_walls.push(t0.elapsed());
            cold_profs.push(take_style_profile());
        }
        // Warm: one engine, warm-up pair, then alternating A/B.
        let mut e = fresh();
        let _ = e.compute_node(doc_a, &target_a);
        let _ = e.compute(doc_a);
        let _ = e.compute(doc_b);
        let mut warm_walls = Vec::new();
        let mut warm_profs = Vec::new();
        for i in 0..7 {
            reset_style_profile();
            let t0 = Instant::now();
            if i % 2 == 0 {
                let _ = e.compute(doc_a);
            } else {
                let _ = e.compute(doc_b);
            }
            warm_walls.push(t0.elapsed());
            warm_profs.push(take_style_profile());
        }
        let cold_wall = med_duration(cold_walls);
        let warm_wall = med_duration(warm_walls);
        let mut pc = StyleProfile::default();
        pc.elements = cold_profs[0].elements;
        pc.collect = med_bucket(&cold_profs, |p| p.collect);
        pc.winners = med_bucket(&cold_profs, |p| p.winners);
        pc.identity = med_bucket(&cold_profs, |p| p.identity);
        pc.intern = med_bucket(&cold_profs, |p| p.intern);
        pc.all_props = med_bucket(&cold_profs, |p| p.all_props);
        pc.sharing_hits = cold_profs[0].sharing_hits;
        let mut pw = StyleProfile::default();
        pw.elements = warm_profs[0].elements;
        pw.collect = med_bucket(&warm_profs, |p| p.collect);
        pw.winners = med_bucket(&warm_profs, |p| p.winners);
        pw.identity = med_bucket(&warm_profs, |p| p.identity);
        pw.intern = med_bucket(&warm_profs, |p| p.intern);
        pw.all_props = med_bucket(&warm_profs, |p| p.all_props);
        pw.sharing_hits = warm_profs[0].sharing_hits;
        (cold_wall, pc, warm_wall, pw)
    }

    println!("style-profile M78 sharing cache (LRU 32, shipped): cold vs warm, via StyleEngine::compute:");
    // Pair 1 — wiki anchor: same 7-rule sheet, different text.
    {
        let wiki_a = wiki_markup(1150);
        let wiki_b = wiki_markup_text(1150, 10_000);
        let doc_a = parse_document(&wiki_a).document;
        let doc_b = parse_document(&wiki_b).document;
        let (author_sheets, _) = collect_author_stylesheets(&doc_a);
        let (cold, pc, warm, pw) = compute_pair(&doc_a, &doc_b, &author_sheets);
        // M78 finding (see eval §1): the "cold" run is NOT cold —
        // the cache shares WITHIN the pass too (only 10-11
        // distinct keys on the anchor, so a fresh engine hits
        // ~100% after the first occurrence of each key). The
        // cold-vs-warm cut is therefore small by construction;
        // the cache's real effect is cold-vs-anchor: the
        // key+lookup hit path is cheaper than the winner-table
        // path (collect + winners + identity + lookup) it
        // replaces, so the FIRST pass is already faster. The
        // feature-on wall overstates the shipped saving: hits
        // also skip ~8 of the 9 Instant pairs per element, and
        // the shipped binary has no pairs at all — the shipped
        // effect is the goto bench, not this number.
        let cut_warm = (ms(cold) - ms(warm)) / ms(cold) * 100.0;
        let cut_anchor = (ms(anchor_wall) - ms(cold)) / ms(anchor_wall) * 100.0;
        println!(
            "  pair wiki-anchor: cold {:>8.2} ms (sharing_hits={}/{}), warm {:>8.2} ms (sharing_hits={}/{}), anchor {:>8.2} ms (median of 7)",
            ms(cold),
            pc.sharing_hits,
            pc.elements,
            ms(warm),
            pw.sharing_hits,
            pw.elements,
            ms(anchor_wall)
        );
        println!(
            "    cold-vs-warm cut {:>5.1}% (small by construction — cold already hits ~100% within the pass); cold-vs-anchor cut {:>5.1}%",
            cut_warm,
            cut_anchor
        );
        println!(
            "    warm collect {:.2} -> {:.2} ms, winners {:.2} -> {:.2}, identity {:.2} -> {:.2}, intern {:.2} -> {:.2}, all_props {:.2} -> {:.2} (cold -> warm)",
            ms(pc.collect),
            ms(pw.collect),
            ms(pc.winners),
            ms(pw.winners),
            ms(pc.identity),
            ms(pw.identity),
            ms(pc.intern),
            ms(pw.intern),
            ms(pc.all_props),
            ms(pw.all_props)
        );
    }
    // Pair 2 — classed B-500: the capacity stress case (probe
    // projected ~0%: ~600 distinct keys cycling with period 100
    // > 32 — the cache is not expected to help here).
    {
        let css = series_css('B', 500);
        let sheet = Stylesheet::parse(&css);
        let ca = wiki_markup_classed(1150);
        let cb = wiki_markup_classed_text(1150, 10_000);
        let doc_a = parse_document(&ca).document;
        let doc_b = parse_document(&cb).document;
        let (cold, _pc, warm, pw) = compute_pair(&doc_a, &doc_b, &[sheet]);
        let cut = (ms(cold) - ms(warm)) / ms(cold) * 100.0;
        println!(
            "  pair classed-B500: cold {:>8.2} ms, warm {:>8.2} ms, cut {:>5.1}% (median of 7; capacity stress — no win expected)",
            ms(cold),
            ms(warm),
            cut
        );
        println!(
            "    warm sharing_hits={}/{} ({:.1}%)",
            pw.sharing_hits,
            pw.elements,
            pw.sharing_hits as f64 / pw.elements as f64 * 100.0
        );
    }
}
