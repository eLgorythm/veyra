//! `veyra layout-fuzz` — mutation fuzzer for the layout engine.
//! Mutates HTML documents (with layout-relevant CSS) and runs
//! parse → style → layout under `catch_unwind`. Same deterministic
//! xorshift RNG as `veyra fuzz`; panics are counted and written to
//! the crashes dir.

use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use crate::fuzz::Rng;
use veyra_html::parse_document;
use veyra_layout::{
    layout_document, lengths::style_keyword, Display, FallbackMeasurer, LayoutNode, LayoutSize,
    LayoutTree, Position,
};
use veyra_style::{collect_author_stylesheets, PropertyId, StyleEngine};

/// Layout invariants checked on every fuzz iteration (M9). Only
/// properties that hold for ANY input are asserted here — a
/// violation is a real engine bug:
/// - all geometry finite, content sizes non-negative;
/// - flex items with non-negative margins on the main axis never
///   start before the container's content box on that axis
///   (non-reverse directions only: in reverse directions an
///   overflowing line legitimately starts before the box);
/// - flex items whose effective cross alignment is flex-start /
///   stretch / baseline never start before the container on the
///   cross axis, and stay inside it on that axis when they fit
///   (flex-end / center can shift an item before the box when the
///   item is larger than its line, so they are not checked).
/// Grid items are NOT containment-checked: a grid track may be
/// wider than the container (e.g. a 300px fixed track in a 300px
/// container next to a 2fr track that gets 0), and an item's
/// automatic minimum size (min-content) may make it wider than
/// its area, so a narrow item can legitimately stick out past
/// the container's edge (CSS Grid §10.5 + §6.4). Fuzzing caught
/// exactly this case and the engine was right — see
/// docs/LAYOUT_HARDENING_EVALUATION.md.
fn check_tree_invariants(tree: &LayoutTree) -> Result<(), String> {
    fn finite(v: f32, what: &str) -> Result<(), String> {
        if v.is_finite() {
            Ok(())
        } else {
            Err(format!("non-finite geometry: {what} = {v}"))
        }
    }
    /// Effective cross alignment of a flex item: its align-self,
    /// or the container's align-items when align-self is auto.
    fn cross_align(item: &LayoutNode, container: &LayoutNode) -> String {
        let own = style_keyword(&item.style, PropertyId::AlignSelf).unwrap_or("auto");
        if own != "auto" {
            return own.to_string();
        }
        style_keyword(&container.style, PropertyId::AlignItems)
            .unwrap_or("normal")
            .to_string()
    }
    fn walk(node: &LayoutNode, depth: usize) -> Result<(), String> {
        if depth > 64 {
            return Err("layout tree deeper than 64 levels".to_string());
        }
        let c = &node.box_model.content;
        finite(c.x, "content.x")?;
        finite(c.y, "content.y")?;
        finite(c.width, "content.width")?;
        finite(c.height, "content.height")?;
        if c.width < 0.0 || c.height < 0.0 {
            return Err(format!("negative content size: {}x{}", c.width, c.height));
        }
        finite(node.box_model.margin.left, "margin.left")?;
        finite(node.box_model.margin.right, "margin.right")?;
        finite(node.box_model.margin.top, "margin.top")?;
        finite(node.box_model.margin.bottom, "margin.bottom")?;
        if matches!(node.display, Display::Flex | Display::InlineFlex) {
            let direction = style_keyword(&node.style, PropertyId::FlexDirection).unwrap_or("row");
            let row = !direction.starts_with("column");
            let reverse = direction.contains("reverse");
            for child in &node.children {
                if child.display == Display::None
                    || matches!(child.position, Position::Absolute | Position::Fixed)
                {
                    continue;
                }
                let mb = child.margin_box();
                let m = &child.box_model.margin;
                // Main-axis start (non-reverse only).
                if !reverse {
                    if row {
                        if m.left >= 0.0 && mb.x < c.x - 0.01 {
                            return Err(format!(
                                "flex item starts before container on x: {} < {}",
                                mb.x, c.x
                            ));
                        }
                    } else if m.top >= 0.0 && mb.y < c.y - 0.01 {
                        return Err(format!(
                            "flex item starts before container on y: {} < {}",
                            mb.y, c.y
                        ));
                    }
                }
                // Cross-axis containment, only for alignments
                // whose offset can never be negative.
                let align = cross_align(child, node);
                let safe_cross = matches!(align.as_str(), "flex-start" | "start" | "stretch" | "normal" | "baseline");
                if safe_cross {
                    if row {
                        if m.top >= 0.0 && mb.y < c.y - 0.01 {
                            return Err(format!(
                                "flex item starts before container on cross axis: {} < {}",
                                mb.y, c.y
                            ));
                        }
                        if mb.height <= c.height + 0.01 && mb.bottom() > c.bottom() + 0.01 {
                            return Err(format!(
                                "flex item overflows container on cross axis: {} > {}",
                                mb.bottom(),
                                c.bottom()
                            ));
                        }
                    } else {
                        if m.left >= 0.0 && mb.x < c.x - 0.01 {
                            return Err(format!(
                                "flex item starts before container on cross axis: {} < {}",
                                mb.x, c.x
                            ));
                        }
                        if mb.width <= c.width + 0.01 && mb.right() > c.right() + 0.01 {
                            return Err(format!(
                                "flex item overflows container on cross axis: {} > {}",
                                mb.right(),
                                c.right()
                            ));
                        }
                    }
                }
            }
        }
        for child in &node.children {
            walk(child, depth + 1)?;
        }
        Ok(())
    }
    match &tree.root {
        Some(root) => walk(root, 0),
        None => Ok(()),
    }
}

/// Deterministic checksum of a layout tree's geometry (same input
/// must produce the same checksum — catches RNG/time/order
/// dependence in layout).
fn tree_checksum(tree: &LayoutTree) -> u64 {
    fn walk(node: &LayoutNode, acc: &mut u64) {
        let c = &node.box_model.content;
        for v in [c.x, c.y, c.width, c.height] {
            *acc = acc.wrapping_add(v.to_bits() as u64).wrapping_mul(0x9E3779B97F4A7C15);
        }
        for child in &node.children {
            walk(child, acc);
        }
    }
    let mut acc = 0xC0FFEEu64;
    if let Some(root) = &tree.root {
        walk(root, &mut acc);
    }
    acc
}

fn layout_once(input: &str) -> (LayoutTree, u64) {
    let doc = parse_document(input).document;
    let mut engine = StyleEngine::new();
    let (sheets, _ext) = collect_author_stylesheets(&doc);
    for sheet in sheets {
        engine.add_author_stylesheet(sheet);
    }
    let styles = engine.compute(&doc);
    let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FallbackMeasurer);
    let checksum = tree_checksum(&tree);
    (tree, checksum)
}

const FRAGMENTS: &[&str] = &[
    "display:flex", "display:inline-flex", "display:flow-root", "display:none",
    "position:absolute", "position:relative", "position:fixed", "flex-grow:1",
    "flex-shrink:0", "flex-basis:50%", "order:2", "gap:10px", "margin:auto",
    "width:50%", "height:100%", "min-width:0", "max-width:100px",
    "box-sizing:border-box", "overflow:hidden", "overflow:auto", "z-index:3",
    "vertical-align:super", "text-align:center", "white-space:pre",
    "justify-content:space-between", "align-items:stretch", "flex-wrap:wrap",
    "top:10px", "left:5%", "right:0", "bottom:0", "padding:10px 20px",
    "<div>", "</div>", "<span>", "margin: -5px", "width:0", "height:0",
    "line-height:2", "font-size:32px",
    // M9: grid fragments.
    "display:grid", "display:inline-grid", "grid-template-columns:1fr 1fr",
    "grid-template-columns:repeat(3, 1fr)", "grid-template-columns:100px 1fr",
    "grid-template-columns:minmax(100px, 1fr) auto",
    "grid-template-columns:repeat(auto-fill, minmax(100px, 1fr))",
    "grid-template-columns:repeat(auto-fit, minmax(50px, 1fr))",
    "grid-template-rows:50px 1fr", "grid-auto-rows:30px", "grid-auto-columns:80px",
    "grid-auto-flow:column", "grid-auto-flow:row dense", "grid-auto-flow:column dense",
    "grid-column:1 / 3", "grid-column:span 2", "grid-column:-1", "grid-row:2",
    "grid-row:span 3", "grid-column-start:2", "grid-row-end:-1",
    "justify-items:center", "justify-self:end", "align-self:baseline",
    "justify-content:center", "align-content:space-between",
    "flex-flow:column wrap", "flex-flow:row-reverse wrap-reverse",
    "margin-left:auto", "margin-top:auto", "align-content:normal",
    "align-items:baseline", "min-width:auto", "flex:1 1 0px",
];

fn seed_corpus() -> Vec<String> {
    vec![
        "<body style=\"margin:0\"><div style=\"display:flex;width:300px\"><div style=\"flex-grow:1\">a</div><div style=\"width:50px\">b</div></div></body>".to_string(),
        "<div style=\"position:relative;width:200px;height:100px\"><div style=\"position:absolute;top:10px;left:5px;width:50px\">x</div></div>".to_string(),
        "<div style=\"width:150px\">some text here and more words to wrap around the line</div>".to_string(),
        "<div><div><div style=\"margin:10px\"><p style=\"margin:20px\">deep</p></div></div></div>".to_string(),
        "<div style=\"display:flex;flex-direction:column;gap:5px;align-items:center\"><span>a</span><span>bb</span></div>".to_string(),
        "<style>p{margin:16px 0} .box{width:100px;height:50px;overflow:hidden}</style><body><p>one</p><div class=\"box\"><div style=\"width:200px\">wide</div></div></body>".to_string(),
        "<div style=\"display:inline-block\">aaaa bbbb</div> <span style=\"vertical-align:super\">x</span>".to_string(),
        // M9: grid seeds.
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:300px\"><div style=\"height:10px\">a</div><div style=\"height:10px\">b</div><div style=\"height:10px\">c</div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(auto-fit, minmax(100px, 1fr));width:450px\"><div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 1fr;grid-template-rows:50px 1fr;height:200px;width:300px\"><div style=\"grid-column:1 / 3\">a</div><div>b</div><div style=\"grid-row:2\">c</div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"display:grid;grid-auto-flow:column dense;grid-template-rows:20px 20px;width:300px\"><div style=\"height:10px\">a</div><div style=\"grid-column:span 2;height:10px\">b</div><div style=\"height:10px\">c</div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"display:flex;width:300px;flex-wrap:wrap;align-items:baseline\"><div style=\"font-size:32px\">a</div><div style=\"flex:1 1 100px;max-width:120px\">b</div><div style=\"margin-left:auto\">c</div></div></body>".to_string(),
        "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:minmax(50px, auto) 2fr;width:300px\"><div>aaaaaaaaaa</div><div style=\"display:flex\"><div style=\"flex:1\">x</div><div style=\"width:20px\">y</div></div></div></body>".to_string(),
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

pub fn run_layout_fuzz(iterations: usize, seed: u64, crashes_dir: &str) -> i32 {
    let mut rng = Rng(seed);
    let seeds = seed_corpus();
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);
    let crashes = PathBuf::from(crashes_dir);
    println!("veyra layout-fuzz: {iterations} iterations, seed 0x{seed:016x}, {} seeds", seeds.len());
    for i in 0..iterations {
        let base = &seeds[rng.next() as usize % seeds.len()];
        let input = mutate(&mut rng, base);
        let input_len = input.len();
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let (tree, checksum) = layout_once(&input);
            // M9 invariants: any violation is a real engine bug.
            check_tree_invariants(&tree)?;
            // Determinism: the same input lays out identically.
            let (_tree2, checksum2) = layout_once(&input);
            if checksum != checksum2 {
                return Err("non-deterministic layout".to_string());
            }
            // Walk the tree so geometry is actually exercised.
            let n = tree.element_count();
            let _ = tree.root.as_ref().map(|r| r.subtree_union());
            Ok(n)
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        let failed = match &result {
            Ok(Ok(_)) => false,
            Ok(Err(msg)) => {
                eprintln!("INVARIANT FAILED on iteration {i}: {msg}");
                true
            }
            Err(_) => {
                eprintln!("PANIC on iteration {i} ({input_len} bytes)");
                true
            }
        };
        if failed {
            panics += 1;
            if std::fs::create_dir_all(&crashes).is_ok() {
                let path = crashes.join(format!("layout-fuzz-{seed:016x}-{i}.html"));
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
        "layout-fuzz done: {iterations} iterations, {panics} panics, slowest iteration {} µs (#{})",
        slowest.0, slowest.1
    );
    if panics == 0 {
        0
    } else {
        1
    }
}
