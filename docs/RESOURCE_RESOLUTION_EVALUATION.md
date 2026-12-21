# Resource Resolution Evaluation (M213)
## 1. Scope
base+srcset+@import per M213_PLAN.
## 2. Baseline
M212 689339b, regresi 376, jscompat 149, matrix 221/136, gate READY.

## 3. Implementation
- `veyra-core::resource_url`: `document_base_url` (first `<base href>` tree order, resolved vs doc URL), srcset parser (data: commas survive), candidate choice (w: smallest covering sizes*dpr; x: smallest >= dpr), sizes (max/min-width, px/vw/em/rem, default 100vw).
- Root-cause fix: `remove_dot_segments` dropped trailing slash (RFC 3986 violation) — `<base href="/sub/">` + `a.png` chained to `/a.png`. Now preserved.
- Consumers aligned on base+chosen candidate: `collect_resources` (viewport param), preload scan (two-pass, base document-wide, srcset at 800px approx), dynamic-load scan, computed_styles external lookup, background-image collect, apply_image_sizes, paint lookup (tree viewport), JS `resolve_url_input` (fetch/anchor/img/script reflected), `img_src_url` (complete/natural/currentSrc), new `document.baseURI`, img `currentSrc`/`srcset`/`sizes` reflected.
- `@import`: engine expansion, leading imports only (non-leading dropped per spec), recursive depth<=8, <=32 imports/top sheet, cycle skip, media wrapped as CssRule::Media, fetched via fetch_many_logged (CSP style-src/interception/network log), imported rules spliced before own rules. External (batch1, dynamic link) + inline `<style>` (expanded pre-style-pass, keyed by node ptr via AuthorSheet::Inline.node; CSP nonce gate honored).
- Pin flips: css-import pw+bidi (imported rule applies, fetched), scan base test.

## 4. Gate
`playwright-res-resolution` + `puppeteer-res-resolution-bidi` 8/8 both; negctl M212 0/8 both (pw verified pre-chain, bidi in chain).

## 5. Deviations / remainders
- DPR fixed 1.0 in choice (no devicePixelRatio source wired).
- sizes: only max/min-width + px/vw/em/rem; calc() etc fall to 100vw.
- @import supports()/layer conditions not parsed (media string only); frame inline @import not expanded (frames apply inline only, existing); dynamic `<style>` append still not applied (M211 pin) so its @import neither.
- Preload scan srcset choice at 800px may warm wrong candidate when viewport differs (loader still correct).
- `<picture>`/`<source srcset>` not collected (follow-up).

## 6. Builder results (2026-12-19)
Gate 8/8 both, negctl 0/8 both. Battery default 2085/0, realtext 2106/1 (known flake measurer_counters_add_up), nodefault 2085/0, stub 85/0, TND 104/47 set identical canonical, fuzz ok, M11 style+geometry hashes unmoved. Regresi 377/378 in-suite (red: puppeteer-first-use-bidi timing median 53.7-55.8ms vs 50ms, known flake M204-M212; isolated reruns still red under load 1.47 — parent adjudication), raw 17/17, Gate3 23/23, jscompat 149+149+6 (CDP context-destroyed flake in-suite, isolated rerun 149 green), matrix 221/136. Binary debug 37b8e669 release 99d9a673. Chain died once in VM restart at regresi 95/378, resumed per-script.

## 7. Parent verdict (2026-12-19)
DONE parent-verified. Gate 8/8 dua jalur negctl 0/8; battery 2085/2107/2085 stub 85/0 TND identik M11 utuh; regresi parent 378/378; raw 17/17; Gate3 23/23; jscompat 149+149+6; matrix 221/136. Gate READY.
