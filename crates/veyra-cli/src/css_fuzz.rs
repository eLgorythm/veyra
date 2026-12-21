//! `veyra css-fuzz` — mutation fuzzer for the CSS parser, selector
//! parser and style computation. Same deterministic xorshift RNG as
//! `veyra fuzz`; panics are counted and written to the crashes dir.
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use crate::fuzz::Rng;
use veyra_css::{SelectorList, Stylesheet};
use veyra_html::parse_document;
use veyra_style::StyleEngine;

const FRAGMENTS: &[&str] = &[
    "p { color: red; }", "div > span", ".a#b", "[href^=\"x\"]", ":nth-child(2n+1)",
    ":not(.x)", "@media screen {", "@import url(a.css);", "@font-face {",
    "/* comment */", "url(", "\"str", "'bad", "#fff", "10px", "50%", "!important",
    "{", "}", ";", ":", ",", "var(--x)", "rgb(1,2,3)", "\\41", "&amp;", "<style>",
    "color:", "margin: 1px 2px;", "font: italic bold 12px/1.5 Arial;",
];

fn seed_corpus() -> Vec<String> {
    vec![
        "p { color: red; margin: 0; } div.big { display: block; font-size: 16px; }".to_string(),
        "@media screen { a { color: #0000ee; } } @font-face { font-family: X; src: url(x.woff); }".to_string(),
        "ul li:first-child { font-weight: bold; } [data-x~=y] { opacity: 0.5; }".to_string(),
        ":root { --main: #ff0000; } body { color: var(--main, black); background: white; }".to_string(),
        "p { color: ; } bad !!! { } div { color: green }".to_string(),
        "h1, h2, h3 { font-family: Arial, sans-serif; }".to_string(),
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

pub fn run_css_fuzz(iterations: usize, seed: u64, crashes_dir: &str) -> i32 {
    let mut rng = Rng(seed);
    let seeds = seed_corpus();
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);
    let crashes = PathBuf::from(crashes_dir);
    println!("veyra css-fuzz: {iterations} iterations, seed 0x{seed:016x}, {} seeds", seeds.len());
    // A fixed sample document for style computation.
    let sample_doc = parse_document(
        "<html><head><title>T</title></head><body><div id=\"main\" class=\"wrap\"><p class=\"a\">one</p><p class=\"b\">two</p><span>x</span></div></body></html>",
    )
    .document;
    for i in 0..iterations {
        let base = &seeds[rng.next() as usize % seeds.len()];
        let input = mutate(&mut rng, base);
        let input_len = input.len();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let sheet = Stylesheet::parse(&input);
            let _css = sheet.to_css();
            let _ = sheet.style_rules().len();
            // Selector parsing on the raw input (may fail — that is fine).
            let _ = SelectorList::parse(&input);
            // Style computation with the (possibly garbage) sheet.
            let mut engine = StyleEngine::new();
            engine.add_author_stylesheet(sheet);
            let _map = engine.compute(&sample_doc);
            input_len
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC on iteration {i} ({input_len} bytes)");
            if std::fs::create_dir_all(&crashes).is_ok() {
                let path = crashes.join(format!("css-fuzz-{seed:016x}-{i}.css"));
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
        "css-fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
