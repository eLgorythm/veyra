//! `veyra fuzz` — mutation fuzzer for the HTML tokenizer + tree builder.
//!
//! Deterministic xorshift RNG (fixed default seed). Each iteration builds
//! a mutated input from the seed corpus, parses it inside
//! `catch_unwind`, serializes the result, and walks the tree. A panic
//! writes the offending input to the crashes directory and is counted,
//! not hidden: the exit code is non-zero when any input panicked.

use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use veyra_dom::{node_count, outer_html};
use veyra_html::parse_document;

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const FRAGMENTS: &[&str] = &[
    "<div>", "</div>", "<p>", "</p>", "<table>", "</table>", "<tr>", "<td>",
    "<svg>", "</svg>", "<math>", "</math>", "<template>", "</template>",
    "<a>", "</a>", "<b>", "</b>", "<!--", "-->", "<![CDATA[", "]]>",
    "&amp;", "&lt;", "&#65;", "<", ">", "=", "\"", "'", "\n", " ",
    "<plaintext>", "<title>", "</title>", "<script>", "</script>",
    "<select>", "<option>", "<li>", "<!-->", "<!DOCTYPE html>",
    "<foreignObject>", "</foreignObject>", "<![CDATA[x]]>",
];

fn seed_corpus() -> Vec<String> {
    let mut seeds = Vec::new();
    // Fixture files when run from the workspace root.
    for name in ["basic.html", "malformed.html", "table.html", "form.html"] {
        let path = format!("tests/fixtures/{name}");
        if let Ok(text) = std::fs::read_to_string(&path) {
            seeds.push(text);
        }
    }
    // Inline seeds so fuzzing also works outside the workspace.
    seeds.push("<html><head><title>T</title></head><body><p>hi<b>bold".to_string());
    seeds.push("<table><tr><td>1<td>2</tr><tr><td>3</table>".to_string());
    seeds.push("<svg><circle r=\"1\"><foreignObject><div><![CDATA[x]]></div></svg>".to_string());
    seeds.push("<a><p></a></p><b><i>1</b>2</i>3".to_string());
    seeds
}

fn mutate(rng: &mut Rng, input: &str) -> String {
    let mut bytes = input.as_bytes().to_vec();
    let ops = 1 + rng.below(4);
    for _ in 0..ops {
        if bytes.is_empty() {
            break;
        }
        match rng.below(6) {
            // Byte flip.
            0 => {
                let i = rng.below(bytes.len());
                bytes[i] = rng.next() as u8;
            }
            // Truncate.
            1 => {
                let at = rng.below(bytes.len() + 1);
                bytes.truncate(at);
            }
            // Duplicate a chunk.
            2 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.below(bytes.len() - start + 1)).min(bytes.len());
                let chunk = bytes[start..end].to_vec();
                let at = rng.below(bytes.len() + 1);
                bytes.splice(at..at, chunk);
            }
            // Insert a fragment.
            3 => {
                let frag = FRAGMENTS[rng.below(FRAGMENTS.len())];
                let at = rng.below(bytes.len() + 1);
                bytes.splice(at..at, frag.as_bytes().to_vec());
            }
            // Delete a chunk.
            4 => {
                let start = rng.below(bytes.len());
                let end = (start + rng.below(bytes.len() - start + 1)).min(bytes.len());
                bytes.drain(start..end);
            }
            // Repeat the whole input.
            _ => {
                let copy = bytes.clone();
                bytes.extend_from_slice(&copy);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn run_fuzz(iterations: usize, seed: u64, crashes_dir: &str) -> i32 {
    let mut rng = Rng(seed);
    let seeds = seed_corpus();
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);
    let crashes = PathBuf::from(crashes_dir);
    println!("veyra fuzz: {iterations} iterations, seed 0x{seed:016x}, {} seeds", seeds.len());
    for i in 0..iterations {
        let base = &seeds[rng.below(seeds.len())];
        let input = mutate(&mut rng, base);
        let input_len = input.len();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let out = parse_document(&input);
            let html = outer_html(&out.document.root);
            let _nodes = node_count(&out.document.root);
            html.len()
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC on iteration {i} ({input_len} bytes)");
            if std::fs::create_dir_all(&crashes).is_ok() {
                let path = crashes.join(format!("fuzz-{seed:016x}-{i}.html"));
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
        "fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
