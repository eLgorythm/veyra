//! `veyra js-fuzz` — fuzzer for the JavaScript runtime + DOM bindings.
//!
//! Three parts, all under `catch_unwind` with the same deterministic
//! xorshift RNG as the other fuzzers:
//!
//! (a) Random JS source strings into `BoaRuntime::eval` on an empty
//!     (no-DOM) runtime.
//! (b) Random DOM-operation sequences via a fixed script harness on
//!     a small document: `getElementById`, `querySelector(All)`,
//!     `appendChild` / `removeChild` / `insertBefore` /
//!     `replaceChild`, `textContent` / `innerHTML` setters,
//!     attributes, `className`, `title`, event listeners +
//!     `dispatch_event`, timers.
//! (c) Random module sources (M10) into `BoaRuntime::eval_module`
//!     with a canned in-memory hook: `import`/`export` forms,
//!     cycles, bare/cross-origin specifiers, top-level await,
//!     dynamic `import()`, `import.meta`.
//!
//! The fragments are deliberately bounded: no unbounded `while` /
//! `for` loops and no recursion — Boa 0.22 has no interrupt or
//! timeout mechanism, so an unbounded loop would hang the fuzzer
//! instead of being caught (documented in `docs/JS_EVALUATION.md`).
//! A fresh runtime is built per iteration so a poisoned global
//! cannot leak into the next one.

#[cfg(feature = "js")]
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(feature = "js")]
use std::time::Instant;

#[cfg(feature = "js")]
use crate::fuzz::Rng;

#[cfg(feature = "js")]
use veyra_html::parse_document;
#[cfg(feature = "js")]
use veyra_js::BoaRuntime;

/// Fragments for random JS expressions (part a). No loops, no
/// recursion, no `eval` of attacker-controlled strings beyond one
/// level — every fragment terminates.
#[cfg(feature = "js")]
const EXPR_FRAGMENTS: &[&str] = &[
    "1", "2.5", "0", "-1", "1e3", "NaN", "Infinity", "-Infinity",
    "'hello'", "\"a\\n\\tb\"", "'\\u0041\\u00e9'", "'\\uD800'", "'\\uD83D\\uDE00'",
    "true", "false", "null", "undefined", "[]", "[1,2,3]", "[[1],[2,[]]]",
    "{}", "{a:1,b:'x'}", "{['k'+1]:2}",
    "1+2*3", "(1+2)*3", "10%3", "2**10", "'a'+'b'", "'a'.repeat(3)",
    "'abc'.length", "' abc '.trim()", "'a,b,c'.split(',')",
    "Math.max(1,2,3)", "Math.floor(2.9)", "Math.random()",
    "Number('42')", "String(123)", "Boolean(0)", "Boolean('x')",
    "parseInt('0x10')", "parseFloat('1.5x')", "isNaN(NaN)", "isFinite(1/0)",
    "typeof 1", "typeof 'x'", "typeof {}", "typeof null", "typeof undefined",
    "[1,2,3].map(x=>x*2)", "[1,2,3].filter(x=>x>1)", "[1,2,3].reduce((a,b)=>a+b,0)",
    "(()=>42)()", "(function(x){return x+1;})(41)",
    "let x=1; x", "const o={a:[1,2]}; o.a[1]",
    "try{throw new Error('boom')}catch(e){e.message}",
    "try{null.x}catch(e){'caught'}",
    "JSON.parse('{\"a\":[1,2]}')", "JSON.stringify({a:1})",
    "Object.keys({a:1,b:2})", "Object.values({a:1})",
    "new Date(0).getFullYear()", "new RegExp('a+').test('aaa')",
    "Promise.resolve(42)", "Promise.reject(new Error('p')).catch(()=> 'ok')",
    "queueMicrotask(()=>1)", "1+2", "void 0", "delete ({a:1}).a",
    "Symbol('s')", "10n", "10n+20n", "BigInt(42)",
    "new Array(3).fill(0)", "new Map([[1,2]]).get(1)",
    "new Set([1,1,2]).size", "'x'.charCodeAt(0)",
    "undefined ?? 'dflt'", "null ?? 5", "false || 'or'", "true && 'and'",
    "`tpl ${1+1}`", "'a'.padStart(5,'0')",
];

/// Module-shaped fragments (part c). Bounded like the rest: no
/// unbounded loops, no recursion. Imports resolve through a canned
/// in-memory hook (`./m.js`, `./cycle-a.js`, `./cycle-b.js`); any
/// other specifier fails in the hook — the point is that eval of a
/// module source must never panic, whatever the import graph does.
#[cfg(feature = "js")]
const MODULE_FRAGMENTS: &[&str] = &[
    "export const x = 1;",
    "export default 42;",
    "export function f() { return 1; }",
    "export class C {}",
    "export * from './m.js';",
    "export { x } from './m.js';",
    "export { x as y } from './m.js';",
    "import { x } from './m.js';",
    "import def from './m.js';",
    "import * as ns from './m.js';",
    "import './m.js';",
    "import './cycle-a.js';",
    "import './missing.js';",
    "import 'lodash';",
    "import 'https://other.com/x.js';",
    "import 'veyra:internal';",
    "const m = await import('./m.js');",
    "await import('./m.js');",
    "import.meta.url;",
    "typeof import.meta.resolve;",
    "export const u = import.meta.url;",
    "await Promise.resolve(1);",
    "let x = 1; export { x };",
    "export let y = [1,2,3];",
    "throw new Error('m');",
    "export const broken = ;",
    "import { nope } from './m.js';",
    "globalThis.__fuzz = 1;",
    "export async function g() { await 1; return 2; }",
    "for (let i = 0; i < 3; i++) { }",
    "export const [a, b] = [1, 2];",
    "import { x } from './m.js'; export const z = x + 1;",
];

/// Fixed harness document (part b): a few elements with ids and
/// classes for the DOM-operation scripts to poke at.
#[cfg(feature = "js")]
const HARNESS_HTML: &str = r#"<!DOCTYPE html><html><head><title>Fuzz</title></head>
<body><div id="a" class="x y"><p id="p1">one</p><p id="p2">two</p></div>
<div id="b"><span id="s1">s</span></div><ul id="list"><li>1</li><li>2</li></ul>
</body></html>"#;

/// DOM-operation fragments (part b). Each is a statement (or a few)
/// over the harness document; assembled 1–6 at a time.
#[cfg(feature = "js")]
const DOM_FRAGMENTS: &[&str] = &[
    "document.getElementById('a').textContent = 'mutated';",
    "document.getElementById('p1').textContent += '!';",
    "document.getElementById('a').setAttribute('data-x', '1');",
    "document.getElementById('a').removeAttribute('data-x');",
    "document.getElementById('a').className = 'z';",
    "document.getElementById('b').innerHTML = '<b>bold</b><i>it</i>';",
    "document.getElementById('list').appendChild(document.createElement('li'));",
    "document.getElementById('list').appendChild(document.createTextNode('t'));",
    "document.body.appendChild(document.createElement('div'));",
    "document.getElementById('a').removeChild(document.getElementById('p2'));",
    "try { document.getElementById('p2').remove(); } catch (e) { 'no-remove-method'; }",
    "document.getElementById('a').insertBefore(document.createElement('em'), document.getElementById('p1'));",
    "document.getElementById('a').replaceChild(document.createElement('strong'), document.getElementById('p2'));",
    "document.querySelectorAll('p').length;",
    "document.querySelector('#a .x, #b span');",
    "document.querySelectorAll('div, li, span').length;",
    "document.getElementsByTagName('p').length;",
    "document.getElementsByClassName('x').length;",
    "document.title = 'New Title';",
    "document.title;",
    "document.body.children.length;",
    "document.documentElement.childNodes.length;",
    "document.createComment('c');",
    "document.getElementById('a').addEventListener('click', () => { document.title = 'clicked'; });",
    "document.getElementById('a').click();",
    "document.getElementById('a').addEventListener('input', () => {}, {capture: true});",
    "setTimeout(() => { document.title = 'timer'; }, 0);",
    "setInterval(() => {}, 1000);",
    "console.log('fuzz', 1, [2], {a:3});",
    "console.warn('w'); console.error('e');",
    "document.getElementById('missing');",
    "document.getElementById('a').getAttribute('class');",
    "document.getElementById('a').hasAttribute('id');",
    "document.querySelector('div > p:first-child');",
    "document.querySelector('p:nth-child(2)');",
    "document.getElementById('a').parentNode === document.body;",
    "document.getElementById('p1').parentElement.tagName;",
    "document.getElementById('a').childNodes[0].nodeType;",
    "document.getElementById('a').children[0].tagName;",
    "let n = document.createElement('div'); n.id = 'dyn'; document.body.appendChild(n);",
    "try { document.getElementById('a').appendChild(document.body); } catch (e) { 'cycle'; }",
    "try { document.querySelector('>>>'); } catch (e) { 'bad-sel'; }",
    "try { document.createElement(''); } catch (e) { 'bad-tag'; }",
];

#[cfg(feature = "js")]
fn random_js(rng: &mut Rng) -> String {
    let n = 1 + (rng.next() % 4) as usize;
    let mut out = String::new();
    for _ in 0..n {
        let frag = EXPR_FRAGMENTS[(rng.next() % EXPR_FRAGMENTS.len() as u64) as usize];
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(frag);
    }
    out
}

#[cfg(feature = "js")]
fn random_dom_script(rng: &mut Rng) -> String {
    let n = 1 + (rng.next() % 6) as usize;
    let mut out = String::new();
    for _ in 0..n {
        let frag = DOM_FRAGMENTS[(rng.next() % DOM_FRAGMENTS.len() as u64) as usize];
        out.push_str(frag);
        out.push('\n');
    }
    out
}

#[cfg(feature = "js")]
fn random_module(rng: &mut Rng) -> String {
    let n = 1 + (rng.next() % 4) as usize;
    let mut out = String::new();
    for _ in 0..n {
        let frag = MODULE_FRAGMENTS[(rng.next() % MODULE_FRAGMENTS.len() as u64) as usize];
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(frag);
    }
    out
}

/// Canned module hook for part (c): serves `./m.js` and the
/// `./cycle-a.js` ↔ `./cycle-b.js` cycle; anything else fails.
#[cfg(feature = "js")]
fn canned_module_hook() -> veyra_js::ModuleFetchHook {
    use std::rc::Rc;
    Rc::new(|url: &str, _mode: veyra_js::CredentialsMode| match url {
        "http://example.com/m.js" => {
            Ok("export const x = 1; export default 42;".to_string())
        }
        "http://example.com/cycle-a.js" => Ok(
            "import { bVal } from './cycle-b.js'; export const aVal = 'A' + bVal; export function getA() { return aVal; }"
                .to_string(),
        ),
        "http://example.com/cycle-b.js" => Ok(
            "import { aVal } from './cycle-a.js'; export const bVal = 'B'; export function getB() { return 'B' + aVal; }"
                .to_string(),
        ),
        other => Err(format!("could not find module `{other}`")),
    })
}

/// Run the JS fuzzer. Returns 0 when no iteration panicked.
#[cfg(feature = "js")]
pub fn run_js_fuzz(iterations: usize, seed: u64) -> i32 {
    let mut rng = Rng(seed);
    let mut panics = 0usize;
    let mut slowest = (0u128, 0usize);

    println!("veyra js-fuzz: {iterations} iterations, seed 0x{seed:016x}");
    println!("  part (a): random JS expressions → BoaRuntime::eval");
    for i in 0..iterations {
        let source = random_js(&mut rng);
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(mut rt) = BoaRuntime::new_empty() {
                let _ = rt.eval(&source, "js-fuzz");
                let _ = rt.drain_jobs();
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        // A single slow iteration is worth naming: Boa has no
        // interrupt, so a pathological fragment must be visible,
        // not hidden behind an average.
        if elapsed > 100_000 {
            eprintln!("SLOW (part a) iteration {i}: {elapsed} µs source={source:?}");
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part a) on iteration {i}: source={source:?}");
        }
    }

    println!("  part (b): random DOM-operation scripts → harness document");
    for i in 0..iterations {
        let script = random_dom_script(&mut rng);
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let document = parse_document(HARNESS_HTML).document;
            if let Ok(mut rt) = BoaRuntime::new(&document) {
                let _ = rt.eval(&script, "js-fuzz-dom");
                let _ = rt.drain_jobs();
                // The runtime must still answer afterwards.
                let _ = rt.eval("1+1", "js-fuzz-dom");
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if elapsed > 100_000 {
            eprintln!("SLOW (part b) iteration {i}: {elapsed} µs script={script:?}");
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part b) on iteration {i}: script={script:?}");
        }
    }

    println!("  part (c): random module sources → BoaRuntime::eval_module (canned hook)");
    for i in 0..iterations {
        let source = random_module(&mut rng);
        let started = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(mut rt) = BoaRuntime::new_empty() {
                rt.set_module_fetch_hook(canned_module_hook());
                let _ = rt.eval_module(&source, "http://example.com/fuzz.js");
                let _ = rt.drain_jobs();
                // The runtime must still answer afterwards.
                let _ = rt.eval("1+1", "js-fuzz-module");
            }
        }));
        let elapsed = started.elapsed().as_micros();
        if elapsed > slowest.0 {
            slowest = (elapsed, i);
        }
        if elapsed > 100_000 {
            eprintln!("SLOW (part c) iteration {i}: {elapsed} µs source={source:?}");
        }
        if result.is_err() {
            panics += 1;
            eprintln!("PANIC (part c) on iteration {i}: source={source:?}");
        }
    }

    println!(
        "js-fuzz: {panics} panics / {} iterations (slowest iteration {}: {} µs)",
        iterations * 3, slowest.1, slowest.0
    );
    if panics == 0 { 0 } else { 1 }
}

/// Without the `js` feature there is no runtime to fuzz.
#[cfg(not(feature = "js"))]
pub fn run_js_fuzz(_iterations: usize, _seed: u64) -> i32 {
    eprintln!("veyra js-fuzz: JavaScript disabled — this build was compiled without the `js` feature");
    1
}
