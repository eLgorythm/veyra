//! `veyra paint-fuzz` — mutation fuzzer for the paint engine.
//! Mutates HTML documents (with paint-relevant CSS) and runs
//! parse → style → layout → display list (+ rasterize when the
//! `skia` feature is on) under `catch_unwind`. Same deterministic
//! xorshift RNG as the other fuzzers; panics are counted and written
//! to the crashes dir.

use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use crate::fuzz::Rng;
use veyra_engine_api::{Config, Engine};

const FRAGMENTS: &[&str] = &[
    "background-color:red", "background-color:rgba(0,0,0,0.5)",
    "border:2px solid black", "border:none", "border-radius:10px",
    "border-radius:50%", "border-radius:100px", "box-shadow:2px 2px 4px black",
    "box-shadow:inset 2px 2px 4px black", "text-shadow:1px 1px 2px black",
    "transform:translate(10px, 20px)", "transform:rotate(45deg)",
    "transform:scale(2)", "transform:matrix(1,0,0,1,5,5)",
    "transform-origin:left top", "opacity:0.5", "opacity:0",
    "visibility:hidden", "overflow:hidden", "overflow:auto",
    "background-image:url(bg.png)", "z-index:-1", "z-index:5",
    "position:absolute", "position:fixed", "width:0", "height:0",
    "width:100%", "font-size:32px", "color:transparent",
    "<img alt=\"x\">", "<span>", "</span>", "<div>", "</div>",
    "border-radius:10px / 20px", "box-shadow:0 0 0 10px red",
];

fn seed_corpus() -> Vec<String> {
    vec![
        "<body style=\"margin:0\"><div style=\"width:100px;height:50px;background-color:red;border-radius:10px\">Hi</div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:200px;height:100px;background-color:blue;box-shadow:5px 5px 0 black;transform:rotate(15deg)\">text</div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:150px;height:20px;overflow:hidden\"><div style=\"padding-top:30px\">clipped text here</div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"position:absolute;z-index:-1;width:50px;height:50px;background-color:green\"></div><div style=\"width:50px;height:50px;background-color:red;opacity:0.5\"></div></body>".to_string(),
        "<body style=\"margin:0\"><p style=\"font-size:16px\">a<span style=\"background-color:yellow\">b</span>c</p><img alt=\"photo\" src=\"x.png\" style=\"width:40px;height:30px\"></body>".to_string(),
        "<style>.card{width:120px;height:60px;background-color:#eee;border:1px solid #333;text-shadow:1px 1px #999}</style><body style=\"margin:0\"><div class=\"card\">card</div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"width:80px;height:80px;background-color:red;visibility:hidden\">hidden</div><div style=\"width:80px;height:80px;background-image:url(bg.png)\"></div></body>".to_string(),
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

pub fn run_paint_fuzz(iterations: usize, seed: u64, crashes_dir: &str) -> i32 {
    let mut rng = Rng(seed);
    let seeds = seed_corpus();
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);
    let crashes = PathBuf::from(crashes_dir);
    println!("veyra paint-fuzz: {iterations} iterations, seed 0x{seed:016x}, {} seeds", seeds.len());
    for i in 0..iterations {
        let base = &seeds[rng.next() as usize % seeds.len()];
        let input = mutate(&mut rng, base);
        let input_len = input.len();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut engine = Engine::new(Config::default());
            engine.load_html("fuzz", &input);
            let n = engine.paint().items.len();
            // Rasterize too when the feature is on: exercises the
            // tiny-skia path (fonts, masks, opacity layers).
            #[cfg(feature = "skia")]
            {
                let _ = engine.paint_png(800.0, 600.0);
            }
            n
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC on iteration {i} ({input_len} bytes)");
            if std::fs::create_dir_all(&crashes).is_ok() {
                let path = crashes.join(format!("paint-fuzz-{seed:016x}-{i}.html"));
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
        "paint-fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
