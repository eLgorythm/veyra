//! `veyra composite-fuzz` — mutation fuzzer for the compositor.
//! Mutates HTML documents (with compositor-relevant CSS: scroll
//! containers, opacity, transforms, clips) and runs parse → style
//! → layout → paint → composite (incl. random scroll offsets and
//! scheduler-driven frames) under `catch_unwind`. Same deterministic
//! xorshift RNG as the other fuzzers; panics are counted and written
//! to the crashes dir.

use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use crate::fuzz::Rng;
use veyra_dom::traversal::get_elements_by_tag_name;
use veyra_engine_api::{Config, Engine};

const FRAGMENTS: &[&str] = &[
    "overflow:hidden", "overflow:auto", "overflow:scroll",
    "width:100px;height:100px", "width:0;height:0",
    "opacity:0.5", "opacity:0", "transform:translate(10px, 20px)",
    "transform:rotate(45deg)", "transform:scale(2)",
    "position:absolute", "position:fixed", "z-index:-1", "z-index:5",
    "background-color:red", "background-color:blue",
    "border:2px solid black", "visibility:hidden",
    "<div>", "</div>", "<span>", "</span>", "height:500px",
];

fn seed_corpus() -> Vec<String> {
    vec![
        "<body style=\"margin:0\"><div style=\"width:100px;height:100px;overflow:hidden\"><div style=\"width:100px;height:300px;background-color:red\"></div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:200px;height:100px;overflow:auto\"><div style=\"width:200px;height:50px;background-color:blue\"></div><div style=\"width:200px;height:50px;background-color:green\"></div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:100px;height:100px;overflow:hidden;transform:translate(10px,0)\"><div style=\"width:100px;height:200px;background-color:red;opacity:0.5\"></div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:50px;height:50px;background-color:red;opacity:0.5\"></div><div style=\"width:50px;height:50px;background-color:blue;transform:rotate(15deg)\"></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:150px;height:150px;overflow:scroll\"><p style=\"font-size:16px\">a<span style=\"background-color:yellow\">b</span>c</p><div style=\"height:300px\"></div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"position:absolute;z-index:-1;width:50px;height:50px;background-color:green\"></div><div style=\"width:100px;height:100px;overflow:hidden\"><div style=\"height:400px;background-color:red\"></div></div></body>".to_string(),
    ]
}

fn mutate(rng: &mut Rng, input: &str) -> String {
    let mut bytes = input.as_bytes().to_vec();
    let ops = 1 + rng.next() as usize % 4;
    for _ in 0..ops {
        if bytes.is_empty() {
            break;
        }
        match rng.next() as usize % 6 {
            0 => {
                let i = rng.next() as usize % bytes.len();
                bytes[i] = rng.next() as u8;
            }
            1 => {
                let at = rng.next() as usize % (bytes.len() + 1);
                bytes.truncate(at);
            }
            2 => {
                let start = rng.next() as usize % bytes.len();
                let end = (start + rng.next() as usize % (bytes.len() - start + 1)).min(bytes.len());
                let chunk = bytes[start..end].to_vec();
                let at = rng.next() as usize % (bytes.len() + 1);
                bytes.splice(at..at, chunk);
            }
            3 => {
                let frag = FRAGMENTS[rng.next() as usize % FRAGMENTS.len()];
                let at = rng.next() as usize % (bytes.len() + 1);
                bytes.splice(at..at, frag.as_bytes().to_vec());
            }
            4 => {
                let start = rng.next() as usize % bytes.len();
                let end = (start + rng.next() as usize % (bytes.len() - start + 1)).min(bytes.len());
                bytes.drain(start..end);
            }
            _ => {
                let copy = bytes.clone();
                bytes.extend_from_slice(&copy);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn run_composite_fuzz(iterations: usize, seed: u64, crashes_dir: &str) -> i32 {
    let mut rng = Rng(seed);
    let seeds = seed_corpus();
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);
    let crashes = PathBuf::from(crashes_dir);
    println!("veyra composite-fuzz: {iterations} iterations, seed 0x{seed:016x}, {} seeds", seeds.len());
    for i in 0..iterations {
        let base = &seeds[rng.next() as usize % seeds.len()];
        let input = mutate(&mut rng, base);
        let input_len = input.len();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut engine = Engine::new(Config::default());
            engine.load_html("fuzz", &input);
            // Full pipeline incl. compositing (rasterize when the
            // `skia` feature is on).
            let mut rasterized = 0usize;
            let first = engine.composite_now();
            rasterized += first.rasterized_layers;
            // Random scrolls on random divs (no-ops when the div
            // is not scrollable) + a scheduler-driven frame.
            if let Some(doc) = engine.browser().active_tab().document.as_ref() {
                let root = doc.root.clone();
                let divs = get_elements_by_tag_name(&root, "div");
                if !divs.is_empty() {
                    let n = &divs[rng.next() as usize % divs.len()];
                    let x = (rng.next() % 400) as f32 - 100.0;
                    let y = (rng.next() % 600) as f32 - 100.0;
                    let _ = engine.scroll_node(n, x, y);
                }
            }
            engine.request_frame();
            let _ = engine.composite();
            let second = engine.composite_now();
            rasterized += second.rasterized_layers;
            // PNG output path too (skia only).
            #[cfg(feature = "skia")]
            {
                let _ = engine.composite_png(400.0, 300.0);
            }
            rasterized
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC on iteration {i} ({input_len} bytes)");
            if std::fs::create_dir_all(&crashes).is_ok() {
                let path = crashes.join(format!("composite-fuzz-{seed:016x}-{i}.html"));
                if let Ok(mut f) = std::fs::File::create(&path) {
                    let _ = f.write_all(input.as_bytes());
                    eprintln!("  wrote {}", path.display());
                }
            }
        }
        if (i + 1) % 1000 == 0 {
            println!("  {}/{} iterations, {panics} panics", i + 1, iterations);
        }
    }
    println!(
        "composite-fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
