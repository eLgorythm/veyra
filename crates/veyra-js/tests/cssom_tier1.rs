// Live CSSOM Tier 1 (M239): styleSheets/cssRules identity,
// insertRule/deleteRule ED errors, constructable sheets,
// adoptedStyleSheets ObservableArray, MediaList, declaration.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = r#"<!doctype html><html><head><title>t</title>
<style id="s1">p { color: red; } @media screen { div { color: blue; } }</style>
<link rel="stylesheet" href="a.css">
</head><body><p id="p">x</p><div id="host"></div></body></html>"#;

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match rt.eval(expr, "cssom_tier1_test").expect("eval succeeds") {
        JsValue::Bool(b) => b,
        other => panic!("expected bool from {expr:?}, got {other:?}"),
    }
}

#[test]
fn style_sheets_live_identity() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => document.styleSheets === document.styleSheets && \
         document.styleSheets.length === 2 && \
         document.styleSheets[0] === document.styleSheets.item(0) && \
         document.styleSheets[0] instanceof CSSStyleSheet && \
         document.styleSheets[0] instanceof StyleSheet && \
         document.styleSheets[0].ownerNode === document.getElementById('s1') && \
         document.styleSheets[0].href === null && \
         document.styleSheets[1].href.endsWith('a.css') && \
         document.getElementById('s1').sheet === document.styleSheets[0])()"
    ));
    // cssRules live + stable rule identity; media grouping.
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = document.styleSheets[0]; \
         const rules = sheet.cssRules; \
         if (rules !== sheet.cssRules || rules.length !== 2) return false; \
         const style = rules[0], media = rules[1]; \
         return style instanceof CSSStyleRule && style.type === 1 && \
           style.selectorText === 'p' && style.parentStyleSheet === sheet && \
           style.parentRule === null && \
           media instanceof CSSMediaRule && media.type === 4 && \
           media.conditionText === 'screen' && \
           media.cssRules.length === 1 && \
           media.cssRules[0].parentRule === media && \
           media.media.mediaText === 'screen'; })()"
    ));
}

#[test]
fn insert_delete_errors_ed_order() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = document.styleSheets[0]; \
         const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         return name(() => sheet.insertRule('a {} b {}', 0)) === 'SyntaxError' && \
           name(() => sheet.insertRule('@charset \"utf-8\";', 0)) === 'SyntaxError' && \
           name(() => sheet.insertRule('!!! {', 99)) === 'SyntaxError' && \
           name(() => sheet.insertRule('a { color: red }', 99)) === 'IndexSizeError' && \
           name(() => sheet.insertRule('@import \"x.css\";', 2)) === 'HierarchyRequestError' && \
           name(() => sheet.insertRule('@namespace url(\"urn:x\");', 0)) === 'InvalidStateError' && \
           name(() => sheet.deleteRule(99)) === 'IndexSizeError'; })()"
    ));
    // Insert/delete round-trip + parent nulling + identity.
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = document.styleSheets[0]; \
         const before = sheet.cssRules[0]; \
         const idx = sheet.insertRule('span { color: green; }', 2); \
         if (idx !== 2 || sheet.cssRules.length !== 3) return false; \
         if (sheet.cssRules[0] !== before) return false; \
         const inserted = sheet.cssRules[2]; \
         sheet.deleteRule(2); \
         return sheet.cssRules.length === 2 && \
           inserted.parentStyleSheet === null && \
           inserted.parentRule === null; })()"
    ));
    // Grouping insert: index check BEFORE parse.
    assert!(eval_bool(
        &mut rt,
        "(() => { const media = document.styleSheets[0].cssRules[1]; \
         const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         if (name(() => media.insertRule('!!! {', 99)) !== 'IndexSizeError') return false; \
         if (name(() => media.insertRule('@import \"x.css\";', 0)) !== 'HierarchyRequestError') return false; \
         media.insertRule('span { color: pink; }', 1); \
         const ok = media.cssRules.length === 2 && \
           media.cssRules[1].parentRule === media; \
         media.deleteRule(1); \
         return ok && media.cssRules.length === 1; })()"
    ));
}

#[test]
fn constructable_replace_and_import_drop() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = new CSSStyleSheet(); \
         sheet.replaceSync('@import \"x.css\"; p { color: red; }'); \
         if (sheet.cssRules.length !== 1) return false; \
         const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         return sheet.ownerNode === null && \
           name(() => sheet.insertRule('@import \"y.css\";', 0)) === 'SyntaxError' && \
           name(() => document.styleSheets[0].replaceSync('p {}')) === 'NotAllowedError'; })()"
    ));
    // replace() resolves the sheet; non-constructed rejects.
    assert!(eval_bool(
        &mut rt,
        "(() => { globalThis.__r = 'pending'; \
         const sheet = new CSSStyleSheet({ media: 'print', disabled: true }); \
         if (sheet.media.mediaText !== 'print' || !sheet.disabled) return false; \
         sheet.replace('div { color: blue; }').then((s) => { \
           globalThis.__r = (s === sheet && sheet.cssRules.length === 1) ? 'ok' : 'bad'; }); \
         document.styleSheets[0].replace('p {}').then( \
           () => { globalThis.__r2 = 'resolved'; }, \
           (e) => { globalThis.__r2 = e.name; }); \
         return true; })()"
    ));
    rt.drain_jobs();
    assert!(eval_bool(&mut rt, "globalThis.__r === 'ok'"));
    assert!(eval_bool(
        &mut rt,
        "globalThis.__r2 === 'NotAllowedError'"
    ));
    // baseURL: relative resolves, invalid throws NotAllowedError.
    assert!(eval_bool(
        &mut rt,
        "(() => { const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         const ok = new CSSStyleSheet({ baseURL: 'sub/' }); \
         return ok instanceof CSSStyleSheet && \
           name(() => new CSSStyleSheet({ baseURL: 'https://test:test/' })) === 'NotAllowedError'; })()"
    ));
}

#[test]
fn adopted_observable_array() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const a = new CSSStyleSheet(); a.replaceSync('p { color: red; }'); \
         const b = new CSSStyleSheet(); b.replaceSync('p { color: blue; }'); \
         const host = document.getElementById('host'); \
         const root = host.attachShadow({ mode: 'open' }); \
         if (root.adoptedStyleSheets !== root.adoptedStyleSheets) return false; \
         root.adoptedStyleSheets = [a, b]; \
         if (root.adoptedStyleSheets.length !== 2) return false; \
         if (root.adoptedStyleSheets[0] !== a) return false; \
         root.adoptedStyleSheets.push(a); \
         if (root.adoptedStyleSheets.length !== 3) return false; \
         const removed = root.adoptedStyleSheets.splice(1, 1); \
         if (removed[0] !== b || root.adoptedStyleSheets.length !== 2) return false; \
         root.adoptedStyleSheets[1] = b; \
         if (root.adoptedStyleSheets[1] !== b) return false; \
         root.adoptedStyleSheets.length = 1; \
         if (root.adoptedStyleSheets.length !== 1) return false; \
         const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         return name(() => root.adoptedStyleSheets.push(document.styleSheets[0])) === 'NotAllowedError' && \
           name(() => { root.adoptedStyleSheets = [{}]; }) === 'TypeError' && \
           root.adoptedStyleSheets.length === 1 && \
           document.styleSheets.length === 2; })()"
    ));
    // Document adopted too.
    assert!(eval_bool(
        &mut rt,
        "(() => { const s = new CSSStyleSheet(); s.replaceSync('p { color: teal; }'); \
         document.adoptedStyleSheets = [s]; \
         const ok = document.adoptedStyleSheets[0] === s && \
           document.styleSheets.length === 2; \
         document.adoptedStyleSheets = []; \
         return ok && document.adoptedStyleSheets.length === 0; })()"
    ));
}

#[test]
fn media_list_and_declaration() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = new CSSStyleSheet(); \
         const media = sheet.media; \
         if (media !== sheet.media || media.length !== 0) return false; \
         media.appendMedium('screen'); \
         media.appendMedium('screen'); \
         media.appendMedium('print'); \
         if (media.length !== 2 || media.mediaText !== 'screen, print') return false; \
         if (media.item(1) !== 'print' || media[0] !== 'screen') return false; \
         const name = (fn) => { try { fn(); return 'none'; } \
           catch (e) { return e.name; } }; \
         if (name(() => media.deleteMedium('tv')) !== 'NotFoundError') return false; \
         media.deleteMedium('print'); \
         sheet.media = 'screen and (min-width: 100px)'; \
         return media.mediaText === 'screen and (min-width: 100px)'; })()"
    ));
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = new CSSStyleSheet(); \
         sheet.replaceSync('p { color: red; --X: 1; --x: 2; margin: 1px 2px; }'); \
         const style = sheet.cssRules[0].style; \
         if (style !== sheet.cssRules[0].style) return false; \
         if (!(style instanceof CSSStyleDeclaration)) return false; \
         if (style.getPropertyValue('--X') !== '1') return false; \
         if (style.getPropertyValue('--x') !== '2') return false; \
         style.setProperty('--X', '9'); \
         if (style.getPropertyValue('--x') !== '2') return false; \
         style.setProperty('color', 'blue', 'important'); \
         if (style.getPropertyPriority('color') !== 'important') return false; \
         if (style.color !== 'blue') return false; \
         style.setProperty('not-a-property', 'x'); \
         if (style.getPropertyValue('not-a-property') !== '') return false; \
         const old = style.removeProperty('margin'); \
         return old === '1px 2px' && style.getPropertyValue('margin') === '' && \
           style.item(0) === 'color'; })()"
    ));
    // selectorText set: valid applies, invalid silent.
    assert!(eval_bool(
        &mut rt,
        "(() => { const sheet = new CSSStyleSheet(); \
         sheet.replaceSync('p { color: red; }'); \
         const rule = sheet.cssRules[0]; \
         rule.selectorText = 'div > span'; \
         if (rule.selectorText !== 'div > span') return false; \
         rule.selectorText = '!!!'; \
         return rule.selectorText === 'div > span'; })()"
    ));
}

#[test]
fn dynamic_style_and_disabled() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const el = document.createElement('style'); \
         el.textContent = 'span { color: orange; }'; \
         document.head.appendChild(el); \
         const sheets = document.styleSheets; \
         if (sheets.length !== 3) return false; \
         const sheet = sheets[2]; \
         if (sheet.cssRules[0].selectorText !== 'span') return false; \
         el.textContent = 'em { color: purple; }'; \
         if (sheet.cssRules[0].selectorText !== 'em') return false; \
         sheet.disabled = true; \
         if (!sheet.disabled || !el.disabled) return false; \
         el.disabled = false; \
         if (sheet.disabled) return false; \
         el.remove(); \
         return document.styleSheets.length === 2; })()"
    ));
}
