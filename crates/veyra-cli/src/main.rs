//! `veyra` — developer CLI for Veyra Core (diagnostic tool).
//!
//! Usage:
//!   veyra --version
//!   veyra --help
//!   veyra parse <file.html> [--full]
//!   veyra fuzz [--iterations N] [--seed S] [--crashes-dir DIR]
//!   veyra bench

mod bench;
mod combined;
mod composite_fuzz;
mod css_fuzz;
mod fuzz;
mod image_fuzz;
mod js_fuzz;
mod layout_fuzz;
mod net_fuzz;
mod paint_fuzz;
mod resource_fuzz;

use std::process::ExitCode;
use veyra_dom::{element_count, node_count};
use veyra_engine_api::{Config, DisplayItem, Engine, Layer, LayoutNode, NodeRef};

/// Parse a `--scroll` spec `desc:x,y` where `desc` is a tag
/// (`div`), a tag + id (`div#scroller`), or an id (`#scroller`).
fn parse_scroll_spec(spec: &str) -> Option<(String, f32, f32)> {
    let (desc, xy) = spec.rsplit_once(':')?;
    let (x, y) = xy.split_once(',')?;
    let x: f32 = x.trim().parse().ok()?;
    let y: f32 = y.trim().parse().ok()?;
    if desc.is_empty() {
        return None;
    }
    Some((desc.to_string(), x, y))
}

/// Find the first element matching a `--scroll` desc in the active
/// document (`tag`, `tag#id`, or `#id`).
fn find_scroll_node(engine: &Engine, desc: &str) -> Option<NodeRef> {
    let doc = engine.browser().active_tab().document.as_ref()?;
    let root = &doc.root;
    if let Some((tag, id)) = desc.split_once('#') {
        let node = veyra_dom::traversal::get_element_by_id(root, id)?;
        if tag.is_empty() {
            return Some(node);
        }
        let matches = node
            .borrow()
            .tag_name_lower()
            .is_some_and(|t| t == tag.to_ascii_lowercase());
        if matches {
            Some(node)
        } else {
            None
        }
    } else {
        veyra_dom::traversal::get_elements_by_tag_name(root, desc)
            .into_iter()
            .next()
    }
}

fn print_layer(layer: &Layer, depth: usize) {
    let indent = "  ".repeat(depth);
    let raster = match &layer.raster {
        Some(p) => format!("{}x{}", p.width, p.height),
        None => "none".to_string(),
    };
    let scroll = match &layer.scroll {
        Some(s) => format!(
            " scroll offset=({:.1},{:.1}) max=({:.1},{:.1}) viewport={:.0}x{:.0}",
            s.offset.x, s.offset.y, s.max_offset.x, s.max_offset.y,
            s.viewport_size.width, s.viewport_size.height
        ),
        None => String::new(),
    };
    let clip = match layer.clip {
        Some(c) => format!(" clip=({:.1},{:.1} {:.1}x{:.1})", c.x, c.y, c.width, c.height),
        None => String::new(),
    };
    println!(
        "{indent}#{} {} bounds=({:.1},{:.1} {:.1}x{:.1}) opacity={:.2} transform=[{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}] items={} raster={}{}{}",
        layer.id, layer.name,
        layer.bounds.x, layer.bounds.y, layer.bounds.width, layer.bounds.height,
        layer.opacity,
        layer.transform.a, layer.transform.b, layer.transform.c,
        layer.transform.d, layer.transform.e, layer.transform.f,
        layer.items.len(), raster, clip, scroll
    );
    for child in &layer.children {
        print_layer(child, depth + 1);
    }
}

fn dump_item(item: &DisplayItem) -> String {
    match item {
        DisplayItem::Background { rect, color, radii } => format!(
            "Background rect=({:.1},{:.1} {:.1}x{:.1}) rgba=({},{},{},{}) radii=({:.1},{:.1},{:.1},{:.1})",
            rect.x, rect.y, rect.width, rect.height, color.r, color.g, color.b, color.a,
            radii.top_left, radii.top_right, radii.bottom_right, radii.bottom_left
        ),
        DisplayItem::Border { rect, width, style, color, .. } => format!(
            "Border rect=({:.1},{:.1} {:.1}x{:.1}) width={:.1} style={:?} rgba=({},{},{},{})",
            rect.x, rect.y, rect.width, rect.height, width, style, color.r, color.g, color.b, color.a
        ),
        DisplayItem::BoxShadow { rect, shadow, .. } => format!(
            "BoxShadow rect=({:.1},{:.1} {:.1}x{:.1}) offset=({:.1},{:.1}) blur={:.1} spread={:.1} inset={}",
            rect.x, rect.y, rect.width, rect.height,
            shadow.offset_x, shadow.offset_y, shadow.blur, shadow.spread, shadow.inset
        ),
        DisplayItem::Text { run, .. } => format!(
            "Text glyphs={} font={:.1}px {:?} weight={} rgba=({},{},{},{}) baseline={:.1}",
            run.glyphs.len(), run.font_size, run.font_family, run.font_weight,
            run.color.r, run.color.g, run.color.b, run.color.a, run.baseline
        ),
        DisplayItem::ImagePlaceholder { rect, label } => format!(
            "ImagePlaceholder rect=({:.1},{:.1} {:.1}x{:.1}) label={label:?}",
            rect.x, rect.y, rect.width, rect.height
        ),
        DisplayItem::Image { rect, image, repeat } => format!(
            "Image rect=({:.1},{:.1} {:.1}x{:.1}) {}x{} repeat={repeat}",
            rect.x, rect.y, rect.width, rect.height, image.width, image.height
        ),
        DisplayItem::PushClip { rect } => format!(
            "PushClip rect=({:.1},{:.1} {:.1}x{:.1})",
            rect.x, rect.y, rect.width, rect.height
        ),
        DisplayItem::PopClip => "PopClip".to_string(),
        DisplayItem::PushOpacity { opacity } => format!("PushOpacity {opacity}"),
        DisplayItem::PopOpacity => "PopOpacity".to_string(),
        DisplayItem::PushTransform { transform } => format!(
            "PushTransform [{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}]",
            transform.a, transform.b, transform.c, transform.d, transform.e, transform.f
        ),
        DisplayItem::PopTransform => "PopTransform".to_string(),
    }
}

fn print_help() {
    println!("Veyra — Veyra Core developer CLI");
    println!("Veyra by 0xFND Labs — A lighter way to explore the web.");
    println!();
    println!("Usage:");
    println!("  veyra --version                 Print engine version");
    println!("  veyra --help                    Print this help");
    println!("  veyra parse <file.html> [--full]");
    println!("                                  Parse HTML and dump the DOM");
    println!("  veyra fuzz [--iterations N] [--seed S] [--crashes-dir DIR]");
    println!("                                  Mutation-fuzz the HTML parser");
    println!("  veyra css <file.css>            Parse CSS and print rules + errors");
    println!("  veyra style <file.html>         Print computed display/color/font-size per element");
    println!("  veyra css-fuzz [--iterations N] [--seed S] [--crashes-dir DIR]");
    println!("                                  Mutation-fuzz the CSS parser + style engine");
    println!("  veyra layout <file.html> [--width N] [--height N]");
    println!("                                  Lay out HTML and print the box tree + geometry");
    println!("  veyra layout-fuzz [--iterations N] [--seed S] [--crashes-dir DIR]");
    println!("                                  Mutation-fuzz parse + style + layout");
    println!("  veyra paint <file.html> [--width N] [--height N] [--output out.png] [--dump]");
    println!("                                  Build the display list; write a PNG (needs the skia feature)");
    println!("  veyra paint-fuzz [--iterations N] [--seed S] [--crashes-dir DIR]");
    println!("                                  Mutation-fuzz parse + style + layout + paint (+ rasterize)");
    println!("  veyra composite <file.html> [--width N] [--height N] [--scroll <desc>:<x>,<y>] [--output out.png] [--dump-layers]");
    println!("                                  Composite a frame; write a PNG (needs the skia feature)");
    println!("  veyra composite-fuzz [--iterations N] [--seed S] [--crashes-dir DIR]");
    println!("                                  Mutation-fuzz parse + style + layout + paint + composite (+ scroll)");
    println!("  veyra bench [--profile]         Benchmark the parser (HTML + CSS + layout + paint + composite); --profile prints the M12 per-phase layout table + probe counters per layout bench");
    println!("  veyra fetch <url> [--output <file>] [--dump-headers] [--no-cache]");
    println!("                                  Fetch a URL (needs the network feature); print status, final URL, content-type, body bytes");
    println!("  veyra navigate <url>            Load a URL through the engine (needs the network feature); print final URL, status, title, body bytes");
    println!("  veyra net-fuzz [--iterations N] [--seed S]");
    println!("                                  Fuzz URL resolution + raw HTTP responses into the client");
    println!("  veyra js <file.html> [--dump-dom] [--no-scripts]");
    println!("                                  Load a page, run its inline + module scripts (needs the js feature), print console output + script errors; --dump-dom prints the final DOM. External module entries are fetched by absolute http(s) URL; same-origin rule: a file:// page cannot import http(s) modules");
    println!("  veyra js-eval \"<expr>\" [--module] Evaluate an expression in an empty (no-DOM) runtime and print the result; exit 1 when it throws. With --module, evaluates as a module (top-level import/export allowed) and prints its exported bindings");
    println!("  veyra js-fuzz [--iterations N] [--seed S]");
    println!("                                  Fuzz random JS source + DOM-operation scripts into the runtime");
    println!("  veyra resources <file.html|url>");
    println!("                                  Load a page and print its subresources (kind, URL, status, bytes, cached) + errors + stats; exit 0 even when resources fail");
    println!("  veyra resource-fuzz [--iterations N] [--seed S]");
    println!("                                  Fuzz random HTML + stub HTTP responses into the resource loader");
    println!("  veyra image-fuzz [--iterations N] [--seed S]");
    println!("                                  Fuzz random bytes into the image decoder");
    println!("  veyra devtools [--port 9222] [--profile-dir DIR]    Start the DevTools (CDP) server on 127.0.0.1 (loopback only, opt-in); one blank page; Ctrl-C or Browser.close stops it");
    println!("  veyra bidi [--port 9223] [--profile-dir DIR]        Start the WebDriver BiDi server on 127.0.0.1 (loopback only, opt-in); one blank page; Ctrl-C or browser.close stops it");
    println!("  veyra both [--cdp-port 9222] [--bidi-port 9223]");
    println!("                                  Start ONE engine serving BOTH protocols on 127.0.0.1 (loopback only, opt-in); one blank page shared by both; Ctrl-C or Browser.close / browser.close stops the whole process");
}

fn print_layout_node(node: &LayoutNode, depth: usize) {
    let indent = "  ".repeat(depth);
    let label = match &node.node {
        Some(n) => {
            let borrowed = n.borrow();
            let tag = borrowed.tag_name().unwrap_or("?").to_string();
            let id = borrowed.get_attribute("id").unwrap_or("");
            let class = borrowed.get_attribute("class").unwrap_or("");
            format!("<{tag}> id={id:?} class={class:?}")
        }
        None if node.text.is_some() => format!("(text {:?})", node.text.as_deref().unwrap_or("")),
        None if node.is_anonymous => "(anonymous box)".to_string(),
        None => "(?)" .to_string(),
    };
    let c = node.box_model.content;
    let b = node.border_box();
    println!(
        "{indent}{label} display={:?} position={:?} content=({:.1},{:.1} {:.1}x{:.1}) border=({:.1},{:.1} {:.1}x{:.1})",
        node.display, node.position, c.x, c.y, c.width, c.height, b.x, b.y, b.width, b.height
    );
    if !node.lines.is_empty() {
        println!("{indent}  lines: {}", node.lines.len());
    }
    if node.clip.is_some() {
        let clip = node.clip.unwrap();
        println!(
            "{indent}  clip: ({:.1},{:.1} {:.1}x{:.1}) overflow: {:.1}x{:.1}",
            clip.x, clip.y, clip.width, clip.height, node.overflow_size.width, node.overflow_size.height
        );
    }
    for child in &node.children {
        print_layout_node(child, depth + 1);
    }
}


/// M220 (Low bundle): CLI input files are capped — a stray
/// multi-GB path must not be slurped whole into memory.
fn read_capped_file(path: &str) -> std::io::Result<String> {
    use std::io::Read;
    const MAX_CLI_FILE_BYTES: u64 = 32 * 1024 * 1024;
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_CLI_FILE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_CLI_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file exceeds the 32 MiB CLI input cap",
        ));
    }
    String::from_utf8(buf).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, e)
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            let info = Engine::info();
            println!(
                "{} {} ({} {})",
                info.browser_name, info.version, info.engine_name, info.version
            );
            println!("{}", info.branding);
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") | None => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("parse") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra parse: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let full = args.iter().any(|a| a == "--full");
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra parse: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            engine.load_html("file://parse", &html);
            let browser = engine.browser();
            let tab = browser.active_tab();
            let title = engine.document_title();
            println!("file: {path}");
            println!("title: {}", if title.is_empty() { "(none)" } else { &title });
            if let Some(doc) = &tab.document {
                let root = &doc.root;
                println!("nodes: {}", node_count(root));
                println!("elements: {}", element_count(root));
                println!("quirks mode: {}", doc.quirks_mode);
                let serialized = engine.outer_html().unwrap_or_default();
                if full {
                    println!("--- outer HTML ---");
                    println!("{serialized}");
                } else if serialized.len() > 2000 {
                    println!("--- outer HTML (first 2000 chars; use --full) ---");
                    println!("{}", &serialized[..2000]);
                } else {
                    println!("--- outer HTML ---");
                    println!("{serialized}");
                }
            } else {
                println!("no document loaded");
            }
            ExitCode::SUCCESS
        }
        Some("fuzz") => {
            let mut iterations = 5000usize;
            let mut seed: u64 = 0x46555A5A_20261106;
            let mut crashes_dir = "crashes".to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    "--crashes-dir" => {
                        crashes_dir = args.get(i + 1).cloned().unwrap_or(crashes_dir);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = fuzz::run_fuzz(iterations, seed, &crashes_dir);
            if code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("css") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra css: missing <file.css>");
                return ExitCode::FAILURE;
            };
            let css = match read_capped_file(path) {
                Ok(css) => css,
                Err(err) => {
                    eprintln!("veyra css: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let sheet = veyra_css::Stylesheet::parse(&css);
            println!("file: {path}");
            println!("rules: {}", sheet.rules.len());
            for rule in &sheet.rules {
                println!("{}", rule.to_css());
            }
            println!("errors: {}", sheet.errors().len());
            for err in sheet.errors() {
                println!("  {err}");
            }
            ExitCode::SUCCESS
        }
        Some("style") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra style: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra style: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            engine.load_html("file://style", &html);
            let map = engine.computed_styles().clone();
            let ext = engine.external_stylesheets();
            println!("file: {path}");
            println!("elements with computed styles: {}", map.len());
            for (node, style) in &map.entries {
                let borrowed = node.borrow();
                let Some(tag) = borrowed.tag_name() else { continue };
                let id = borrowed.get_attribute("id").unwrap_or("");
                let class = borrowed.get_attribute("class").unwrap_or("");
                let display = style.get_str("display").map(|v| v.to_css()).unwrap_or_default();
                let color = style.get_str("color").map(|v| v.to_css()).unwrap_or_default();
                let font_size = style.get_str("font-size").map(|v| v.to_css()).unwrap_or_default();
                println!("<{tag}> id={id:?} class={class:?} display={display} color={color} font-size={font_size}");
            }
            if !ext.is_empty() {
                println!("external stylesheets (recorded, NOT fetched):");
                for e in &ext {
                    println!("  {} (media: {})", e.href, e.media);
                }
            }
            ExitCode::SUCCESS
        }
        Some("css-fuzz") => {
            let mut iterations = 5000usize;
            let mut seed: u64 = 0x435353_20261106;
            let mut crashes_dir = "css-crashes".to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    "--crashes-dir" => {
                        crashes_dir = args.get(i + 1).cloned().unwrap_or(crashes_dir);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra css-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = css_fuzz::run_css_fuzz(iterations, seed, &crashes_dir);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("layout") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra layout: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let mut width = 800.0f32;
            let mut height = 600.0f32;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--width" => {
                        width = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(width);
                        i += 2;
                    }
                    "--height" => {
                        height = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(height);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra layout: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra layout: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            engine.load_html("file://layout", &html);
            let tree = engine.layout(width, height);
            println!("file: {path}");
            println!("viewport: {width}x{height}");
            println!("layout nodes: {}", tree.element_count());
            match &tree.root {
                Some(root) => print_layout_node(root, 0),
                None => println!("(empty layout tree)"),
            }
            ExitCode::SUCCESS
        }
        Some("layout-fuzz") => {
            let mut iterations = 5000usize;
            let mut seed: u64 = 0x4C41594F_20261106;
            let mut crashes_dir = "layout-crashes".to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    "--crashes-dir" => {
                        crashes_dir = args.get(i + 1).cloned().unwrap_or(crashes_dir);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra layout-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = layout_fuzz::run_layout_fuzz(iterations, seed, &crashes_dir);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("bench") => {
            // M12 Fase A: --profile prints the per-phase layout
            // table (exclusive ms per phase + probe counters) after
            // each layout bench; without it the output is exactly
            // the M11 table.
            // M14: --real-text shapes with real fonts
            // (RealFontMeasurer) instead of the fallback. It is a
            // build-time mode: without the `real-text` feature
            // compiled in, the flag FAILS LOUDLY (exit non-zero)
            // instead of silently measuring the fallback and
            // labelling it real-text.
            let profile = args.iter().any(|a| a == "--profile");
            let real_text = args.iter().any(|a| a == "--real-text");
            if real_text && !cfg!(feature = "real-text") {
                eprintln!(
                    "veyra bench --real-text: this binary was built without the `real-text` feature.\n\
                     Rebuild with `cargo build --release --features real-text -p veyra-cli`."
                );
                return ExitCode::FAILURE;
            }
            bench::run_bench(profile, real_text);
            ExitCode::SUCCESS
        }
        Some("paint") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra paint: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let mut width = 800.0f32;
            let mut height = 600.0f32;
            let mut output: Option<String> = None;
            let mut dump = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--width" => {
                        width = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(width);
                        i += 2;
                    }
                    "--height" => {
                        height = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(height);
                        i += 2;
                    }
                    "--output" => {
                        output = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--dump" => {
                        dump = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("veyra paint: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra paint: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            engine.load_html("file://paint", &html);
            let (total, counts, dump_lines) = {
                let list = engine.paint();
                let counts = [
                    ("Background", list.count_kind("Background")),
                    ("Border", list.count_kind("Border")),
                    ("BoxShadow", list.count_kind("BoxShadow")),
                    ("Text", list.count_kind("Text")),
                    ("ImagePlaceholder", list.count_kind("ImagePlaceholder")),
                    ("PushClip", list.count_kind("PushClip")),
                    ("PushOpacity", list.count_kind("PushOpacity")),
                    ("PushTransform", list.count_kind("PushTransform")),
                ];
                let dump_lines: Vec<String> = if dump {
                    list.items.iter().enumerate().map(|(i, item)| format!("{i:4} {}", dump_item(item))).collect()
                } else {
                    Vec::new()
                };
                (list.items.len(), counts, dump_lines)
            };
            println!("file: {path}");
            println!("viewport: {width}x{height}");
            println!("display list: {total} items");
            for (kind, n) in counts {
                println!("  {kind}: {n}");
            }
            for line in dump_lines {
                println!("{line}");
            }
            if let Some(out) = output {
                #[cfg(feature = "skia")]
                {
                    match engine.paint_png(width, height) {
                        Some(bytes) => match std::fs::write(&out, &bytes) {
                            Ok(()) => {
                                println!("wrote {out} ({} bytes)", bytes.len());
                                return ExitCode::SUCCESS;
                            }
                            Err(err) => {
                                eprintln!("veyra paint: cannot write {out}: {err}");
                                return ExitCode::FAILURE;
                            }
                        },
                        None => {
                            eprintln!("veyra paint: rasterizer returned no PNG");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                #[cfg(not(feature = "skia"))]
                {
                    eprintln!(
                        "veyra paint: PNG output needs the `skia` feature — this build was compiled without it. \
                         Display list built OK ({total} items); no file written to {out}."
                    );
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Some("paint-fuzz") => {
            let mut iterations = 5000usize;
            let mut seed: u64 = 0x5041494E_20261106;
            let mut crashes_dir = "paint-crashes".to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    "--crashes-dir" => {
                        crashes_dir = args.get(i + 1).cloned().unwrap_or(crashes_dir);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra paint-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = paint_fuzz::run_paint_fuzz(iterations, seed, &crashes_dir);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("composite") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra composite: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let mut width = 800.0f32;
            let mut height = 600.0f32;
            let mut output: Option<String> = None;
            let mut dump_layers = false;
            let mut scrolls: Vec<(String, f32, f32)> = Vec::new();
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--width" => {
                        width = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(width);
                        i += 2;
                    }
                    "--height" => {
                        height = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(height);
                        i += 2;
                    }
                    "--output" => {
                        output = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--dump-layers" => {
                        dump_layers = true;
                        i += 1;
                    }
                    "--scroll" => {
                        let spec = args.get(i + 1).cloned().unwrap_or_default();
                        match parse_scroll_spec(&spec) {
                            Some(s) => scrolls.push(s),
                            None => {
                                eprintln!("veyra composite: bad --scroll spec `{spec}` (want <desc>:<x>,<y>, e.g. div#scroller:0,100)");
                                return ExitCode::FAILURE;
                            }
                        }
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra composite: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra composite: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            engine.load_html("file://composite", &html);
            // Viewport first: scroll offsets are lost when layers
            // are rebuilt for a viewport change, so lay out at the
            // requested size before applying scrolls.
            let _ = engine.layout(width, height);
            for (desc, x, y) in &scrolls {
                match find_scroll_node(&engine, desc) {
                    Some(node) => {
                        if engine.scroll_node(&node, *x, *y) {
                            println!("scrolled `{desc}` to ({x},{y})");
                        } else {
                            eprintln!("veyra composite: `{desc}` is not a scrollable container (no scroll layer)");
                        }
                    }
                    None => {
                        eprintln!("veyra composite: no element matches `{desc}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let out = engine.composite_now();
            let (rasterized, presented, layers) = engine.compositor_stats();
            println!("file: {path}");
            println!("viewport: {width}x{height}");
            println!("backend: {}", engine.compositor_backend_name());
            println!("layers: {layers}");
            println!("rasterized layers this frame: {}", out.rasterized_layers);
            println!("rasterized total: {rasterized}, presented total: {presented}");
            println!("damage: {} rect(s)", out.damage.len());
            for rect in &out.damage {
                println!("  ({:.1},{:.1} {:.1}x{:.1})", rect.x, rect.y, rect.width, rect.height);
            }
            if dump_layers {
                println!("--- layers ---");
                for layer in engine.compositor_layers() {
                    print_layer(layer, 0);
                }
            }
            if let Some(out_path) = output {
                #[cfg(feature = "skia")]
                {
                    match engine.composite_png(width, height) {
                        Some(bytes) => match std::fs::write(&out_path, &bytes) {
                            Ok(()) => {
                                println!("wrote {out_path} ({} bytes)", bytes.len());
                                return ExitCode::SUCCESS;
                            }
                            Err(err) => {
                                eprintln!("veyra composite: cannot write {out_path}: {err}");
                                return ExitCode::FAILURE;
                            }
                        },
                        None => {
                            eprintln!("veyra composite: compositor returned no PNG");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                #[cfg(not(feature = "skia"))]
                {
                    eprintln!(
                        "veyra composite: PNG output needs the `skia` feature — this build was compiled without it. \
                         Frame composited OK ({} layers); no file written to {out_path}.",
                        layers
                    );
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Some("composite-fuzz") => {
            let mut iterations = 5000usize;
            let mut seed: u64 = 0x434F4D50_20261106;
            let mut crashes_dir = "composite-crashes".to_string();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    "--crashes-dir" => {
                        crashes_dir = args.get(i + 1).cloned().unwrap_or(crashes_dir);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra composite-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = composite_fuzz::run_composite_fuzz(iterations, seed, &crashes_dir);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("resources") => {
            let Some(input) = args.get(1) else {
                eprintln!("veyra resources: missing <file.html|url>");
                return ExitCode::FAILURE;
            };
            let mut engine = Engine::new(Config::default());
            if input.starts_with("http://") || input.starts_with("https://") {
                if let Err(e) = engine.navigate(input) {
                    eprintln!("veyra resources: {e}");
                    return ExitCode::FAILURE;
                }
            } else {
                let html = match read_capped_file(input) {
                    Ok(html) => html,
                    Err(err) => {
                        eprintln!("veyra resources: cannot read {input}: {err}");
                        return ExitCode::FAILURE;
                    }
                };
                // A local file has no HTTP origin: relative
                // subresources cannot be fetched in M8 (file:// is
                // not a fetchable scheme) and are recorded as
                // errors, not silently skipped.
                engine.load_html(&format!("file://{input}"), &html);
            }
            println!("page: {input}");
            println!("title: {}", engine.document_title());
            let loaded = engine.loaded_resources();
            let errors = engine.resource_errors();
            let stats = engine.resource_stats();
            // Long URLs (notably data: URLs) would blow out the
            // table; truncate the display, not the data.
            let short = |url: &str| -> String {
                if url.chars().count() > 50 {
                    format!("{}…", url.chars().take(49).collect::<String>())
                } else {
                    url.to_string()
                }
            };
            if loaded.is_empty() && errors.is_empty() {
                println!("resources: (none)");
            } else {
                println!("{:<11} {:<50} {:>6} {:>8} {}", "kind", "url", "status", "bytes", "cached");
                for res in loaded {
                    let kind = match res.kind {
                        veyra_engine_api::ResourceKind::Stylesheet => "Stylesheet",
                        veyra_engine_api::ResourceKind::Script => "Script",
                        veyra_engine_api::ResourceKind::Image => "Image",
                    };
                    println!(
                        "{:<11} {:<50} {:>6} {:>8} {}",
                        kind,
                        short(&res.url),
                        res.status,
                        res.bytes,
                        if res.from_cache { "yes" } else { "no" }
                    );
                }
                for err in errors {
                    let kind = match err.kind {
                        veyra_engine_api::ResourceKind::Stylesheet => "Stylesheet",
                        veyra_engine_api::ResourceKind::Script => "Script",
                        veyra_engine_api::ResourceKind::Image => "Image",
                    };
                    println!("{kind:<11} {:<50} FAILED {}", short(&err.url), err.reason);
                }
            }
            println!(
                "stats: requested={} loaded={} failed={} from_cache={} bytes={}",
                stats.requested, stats.loaded, stats.failed, stats.from_cache, stats.bytes_total
            );
            // Exit 0 even when resources failed: the failures are
            // printed above, not fatal. Exit 1 only on page
            // load/parse failure (handled above).
            ExitCode::SUCCESS
        }
        Some("fetch") => {
            let Some(url) = args.get(1) else {
                eprintln!("veyra fetch: missing <url>");
                return ExitCode::FAILURE;
            };
            let mut output: Option<String> = None;
            let mut dump_headers = false;
            let mut no_cache = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--output" => {
                        output = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--dump-headers" => {
                        dump_headers = true;
                        i += 1;
                    }
                    "--no-cache" => {
                        no_cache = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("veyra fetch: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            #[cfg(not(feature = "network"))]
            {
                let _ = (url, output, dump_headers, no_cache);
                eprintln!("veyra fetch: networking disabled — this build was compiled without the `network` feature");
                return ExitCode::FAILURE;
            }
            #[cfg(feature = "network")]
            {
                use veyra_engine_api::{HttpClient, HyperClient, NetConfig};
                let mut config = NetConfig::default();
                if no_cache {
                    // Zero-size cache: nothing is stored or served.
                    config.cache_max_entries = 0;
                    config.cache_max_bytes = 0;
                }
                let mut client = match HyperClient::new(config) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("veyra fetch: cannot start HTTP client: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                match client.fetch("default", url) {
                    Ok(resp) => {
                        println!("status: {}", resp.status);
                        println!("final url: {}", resp.final_url);
                        println!(
                            "content-type: {}",
                            resp.header("content-type").unwrap_or("(none)")
                        );
                        println!("body: {} bytes", resp.body.len());
                        println!("from cache: {}", resp.from_cache);
                        if dump_headers {
                            println!("--- headers ---");
                            for (name, value) in &resp.headers {
                                println!("{name}: {value}");
                            }
                        }
                        if let Some(path) = output {
                            if let Err(e) = std::fs::write(&path, &resp.body) {
                                eprintln!("veyra fetch: cannot write {path}: {e}");
                                return ExitCode::FAILURE;
                            }
                            println!("wrote: {path}");
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("veyra fetch: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
        Some("navigate") => {
            let Some(input) = args.get(1) else {
                eprintln!("veyra navigate: missing <url>");
                return ExitCode::FAILURE;
            };
            let mut engine = Engine::new(Config::default());
            match engine.navigate(input) {
                Ok(title) => {
                    let tab = engine.browser().active_tab();
                    println!("final url: {}", tab.url);
                    match engine.last_http_status() {
                        Some(status) => println!("http status: {status}"),
                        None => println!("http status: (local scheme)"),
                    }
                    println!(
                        "title: {}",
                        if title.is_empty() { "(none)" } else { &title }
                    );
                    println!("body: {} bytes (outer HTML)", engine.outer_html().map(|h| h.len()).unwrap_or(0));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("veyra navigate: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("net-fuzz") => {
            let mut iterations = 2000usize;
            let mut seed: u64 = 0x4E4554_20261107;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra net-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = net_fuzz::run_net_fuzz(iterations, seed);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("js") => {
            let Some(path) = args.get(1) else {
                eprintln!("veyra js: missing <file.html>");
                return ExitCode::FAILURE;
            };
            let dump_dom = args.iter().any(|a| a == "--dump-dom");
            let no_scripts = args.iter().any(|a| a == "--no-scripts");
            for flag in &args[2..] {
                if flag != "--dump-dom" && flag != "--no-scripts" {
                    eprintln!("veyra js: unknown flag `{flag}`");
                    return ExitCode::FAILURE;
                }
            }
            let html = match read_capped_file(path) {
                Ok(html) => html,
                Err(err) => {
                    eprintln!("veyra js: cannot read {path}: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut engine = Engine::new(Config::default());
            if no_scripts {
                engine.set_scripts_enabled(false);
            }
            // load_html creates the runtime and runs inline scripts
            // automatically (when enabled and the `js` feature is on).
            engine.load_html("file://js", &html);
            for entry in engine.console_logs() {
                let level = match entry.level {
                    veyra_engine_api::ConsoleLevel::Log => "log",
                    veyra_engine_api::ConsoleLevel::Info => "info",
                    veyra_engine_api::ConsoleLevel::Warn => "warn",
                    veyra_engine_api::ConsoleLevel::Error => "error",
                    veyra_engine_api::ConsoleLevel::Debug => "debug",
                };
                println!("console.{level}: {}", entry.message);
            }
            for err in engine.script_errors() {
                println!("script error: {err}");
            }
            // M8: resource summary after the console output.
            let stats = engine.resource_stats();
            println!(
                "resources: loaded={} failed={} bytes={}",
                stats.loaded, stats.failed, stats.bytes_total
            );
            for err in engine.resource_errors() {
                println!("resource error: {:?} {}: {}", err.kind, err.url, err.reason);
            }
            println!("title: {}", engine.document_title());
            if dump_dom {
                println!("--- final DOM ---");
                println!("{}", engine.outer_html().unwrap_or_default());
            }
            // Exit 0 even when scripts threw: the errors are printed,
            // not fatal. Exit 1 only on load/parse failure (above).
            ExitCode::SUCCESS
        }
        Some("js-eval") => {
            let mut module = false;
            let mut expr: Option<String> = None;
            for arg in &args[1..] {
                if arg == "--module" {
                    module = true;
                } else if expr.is_none() {
                    expr = Some(arg.clone());
                } else {
                    eprintln!("veyra js-eval: unexpected argument `{arg}`");
                    return ExitCode::FAILURE;
                }
            }
            let Some(expr) = expr else {
                eprintln!("veyra js-eval: missing \"<expr>\"");
                return ExitCode::FAILURE;
            };
            #[cfg(not(feature = "js"))]
            {
                let _ = (expr, module);
                eprintln!("veyra js-eval: JavaScript disabled — this build was compiled without the `js` feature");
                return ExitCode::FAILURE;
            }
            #[cfg(feature = "js")]
            {
                use veyra_js::BoaRuntime;
                let mut runtime = match BoaRuntime::new_empty() {
                    Ok(rt) => rt,
                    Err(e) => {
                        eprintln!("veyra js-eval: cannot create runtime: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                if module {
                    // No fetch hook in js-eval: the module itself
                    // runs, but its imports fail with a recorded
                    // error (same as an engine without resources).
                    match runtime.eval_module_exports(&expr, "js-eval") {
                        Ok(exports) => {
                            if exports.is_empty() {
                                println!("(no exports)");
                            }
                            for (name, value) in exports {
                                println!("{name} = {value:?}");
                            }
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("error: {e}");
                            ExitCode::FAILURE
                        }
                    }
                } else {
                    match runtime.eval(&expr, "js-eval") {
                        Ok(value) => {
                            println!("{value:?}");
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("error: {e}");
                            ExitCode::FAILURE
                        }
                    }
                }
            }
        }
        Some("js-fuzz") => {
            let mut iterations = 2000usize;
            let mut seed: u64 = 0x4A535F55_20261107;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra js-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = js_fuzz::run_js_fuzz(iterations, seed);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("resource-fuzz") => {
            let mut iterations = 2000usize;
            let mut seed: u64 = 0x5245535F_20261107;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra resource-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = resource_fuzz::run_resource_fuzz(iterations, seed);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("image-fuzz") => {
            let mut iterations = 2000usize;
            let mut seed: u64 = 0x494D475F_20261107;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--iterations" => {
                        iterations = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(iterations);
                        i += 2;
                    }
                    "--seed" => {
                        seed = args
                            .get(i + 1)
                            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                            .unwrap_or(seed);
                        i += 2;
                    }
                    other => {
                        eprintln!("veyra image-fuzz: unknown flag `{other}`");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let code = image_fuzz::run_image_fuzz(iterations, seed);
            if code == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("devtools") => {
            let mut port: u16 = 9222;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra devtools: --port needs a value");
                            return ExitCode::FAILURE;
                        };
                        port = match value.parse() {
                            Ok(p) => p,
                            Err(_) => {
                                eprintln!("veyra devtools: invalid --port `{value}`");
                                return ExitCode::FAILURE;
                            }
                        };
                        i += 2;
                    }
                    "--profile-dir" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra devtools: --profile-dir needs a value");
                            return ExitCode::FAILURE;
                        };
                        std::env::set_var("VEYRA_PROFILE_DIR", value);
                        i += 2;
                    }
                    other => {
                        eprintln!(
                            "veyra devtools: unknown argument `{other}` (only --port/--profile-dir are supported)"
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            let mut server = match veyra_devtools::DevToolsServer::start(port) {
                Ok(server) => server,
                Err(err) => {
                    eprintln!("veyra devtools: {err}");
                    return ExitCode::FAILURE;
                }
            };
            println!(
                "Veyra DevTools listening on 127.0.0.1:{} (loopback only)",
                server.port()
            );
            println!("  webSocketDebuggerUrl: {}", server.browser_ws_url());
            println!("  version: {}", server.version_url());
            println!("  list: {}", server.list_url());
            println!("Press Ctrl-C or send Browser.close to stop.");
            // Blocks until Ctrl-C or Browser.close; the server
            // thread joins the engine thread before returning.
            server.wait();
            println!("Veyra DevTools stopped.");
            ExitCode::SUCCESS
        }
        Some("bidi") => {
            let mut port: u16 = 9223;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra bidi: --port needs a value");
                            return ExitCode::FAILURE;
                        };
                        port = match value.parse() {
                            Ok(p) => p,
                            Err(_) => {
                                eprintln!("veyra bidi: invalid --port `{value}`");
                                return ExitCode::FAILURE;
                            }
                        };
                        i += 2;
                    }
                    "--profile-dir" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra bidi: --profile-dir needs a value");
                            return ExitCode::FAILURE;
                        };
                        std::env::set_var("VEYRA_PROFILE_DIR", value);
                        i += 2;
                    }
                    other => {
                        eprintln!(
                            "veyra bidi: unknown argument `{other}` (only --port/--profile-dir are supported)"
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            let mut server = match veyra_bidi::BidiServer::start(port) {
                Ok(server) => server,
                Err(err) => {
                    eprintln!("veyra bidi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            println!(
                "Veyra BiDi listening on 127.0.0.1:{} (loopback only)",
                server.port()
            );
            println!("  webSocketDebuggerUrl: {}", server.ws_url());
            println!("Press Ctrl-C or send browser.close to stop.");
            // Blocks until Ctrl-C or browser.close; the server
            // thread joins the engine thread before returning.
            server.wait();
            println!("Veyra BiDi stopped.");
            ExitCode::SUCCESS
        }
        Some("both") => {
            // M122: one engine, two listeners. Same `--port`
            // shape as the two subcommands, one flag per side.
            let mut cdp_port: u16 = 9222;
            let mut bidi_port: u16 = 9223;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--cdp-port" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra both: --cdp-port needs a value");
                            return ExitCode::FAILURE;
                        };
                        cdp_port = match value.parse() {
                            Ok(p) => p,
                            Err(_) => {
                                eprintln!("veyra both: invalid --cdp-port `{value}`");
                                return ExitCode::FAILURE;
                            }
                        };
                        i += 2;
                    }
                    "--bidi-port" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra both: --bidi-port needs a value");
                            return ExitCode::FAILURE;
                        };
                        bidi_port = match value.parse() {
                            Ok(p) => p,
                            Err(_) => {
                                eprintln!("veyra both: invalid --bidi-port `{value}`");
                                return ExitCode::FAILURE;
                            }
                        };
                        i += 2;
                    }
                    "--profile-dir" => {
                        let Some(value) = args.get(i + 1) else {
                            eprintln!("veyra both: --profile-dir needs a value");
                            return ExitCode::FAILURE;
                        };
                        std::env::set_var("VEYRA_PROFILE_DIR", value);
                        i += 2;
                    }
                    other => {
                        eprintln!(
                            "veyra both: unknown argument `{other}` (only --cdp-port/--bidi-port/--profile-dir are supported)"
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            let mut server = match combined::CombinedServer::start(cdp_port, bidi_port) {
                Ok(server) => server,
                Err(err) => {
                    eprintln!("veyra both: {err}");
                    return ExitCode::FAILURE;
                }
            };
            println!(
                "Veyra DevTools listening on {} (loopback only)",
                server.cdp_local_addr()
            );
            println!("  webSocketDebuggerUrl: {}", server.cdp_browser_ws_url());
            println!("  version: {}", server.cdp_version_url());
            println!("  list: {}", server.cdp_list_url());
            println!(
                "Veyra BiDi listening on {} (loopback only)",
                server.bidi_local_addr()
            );
            println!("  webSocketDebuggerUrl: {}", server.bidi_ws_url());
            println!("Press Ctrl-C or send Browser.close / browser.close to stop.");
            // Blocks until Ctrl-C or a close on either side; the
            // server joins both listener threads and the single
            // engine thread before returning.
            server.wait();
            println!("Veyra Combined stopped.");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("veyra: unknown command `{other}`");
            print_help();
            ExitCode::FAILURE
        }
    }
}
