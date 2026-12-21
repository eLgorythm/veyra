// Shadow DOM Tier 1 tests (M180, chain item 23b):
// attachShadow open/closed, encapsulation, getRootNode
// composed, event retargeting + composedPath, slots,
// declarative shadow DOM, DocumentFragment.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body>\
<div id=\"host\"><p slot=\"title\">T</p><p>light</p></div>\
<div id=\"dsd\"><template shadowrootmode=\"open\"><span id=\"in\">dsd-body</span></template></div>\
</body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match rt.eval(expr, "shadow_test").expect("eval succeeds") {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

#[test]
fn attach_open_closed_and_errors() {
    let mut rt = new_rt();
    let out = eval_str(
        &mut rt,
        r#"(() => {
          const h = document.getElementById('host');
          const r = h.attachShadow({mode: 'open'});
          const h2 = document.createElement('div');
          const r2 = h2.attachShadow({mode: 'closed'});
          let double = '', badMode = '', noInit = '', badHost = '';
          try { h.attachShadow({mode: 'open'}); } catch (e) { double = e.name + ':' + (e instanceof DOMException); }
          try { document.createElement('div').attachShadow({mode: 'x'}); } catch (e) { badMode = e.name; }
          try { document.createElement('div').attachShadow(); } catch (e) { noInit = e.name; }
          try { document.createElement('input').attachShadow({mode: 'open'}); } catch (e) { badHost = e.name; }
          return [h.shadowRoot === r, r.host === h, r.mode, r.nodeType,
                  r instanceof ShadowRoot, r instanceof DocumentFragment,
                  r instanceof Node, String(h2.shadowRoot), r2.mode,
                  double, badMode, noInit, badHost].join('|');
        })()"#,
    );
    assert_eq!(
        out,
        "true|true|open|11|true|true|true|null|closed|NotSupportedError:true|TypeError|TypeError|NotSupportedError"
    );
}

#[test]
fn encapsulation_and_slots() {
    let mut rt = new_rt();
    let out = eval_str(
        &mut rt,
        r#"(() => {
          const h = document.getElementById('host');
          const r = h.attachShadow({mode: 'open'});
          r.innerHTML = '<span id="s">hi</span><slot name="title"></slot><slot>fb</slot>';
          const slots = r.querySelectorAll('slot');
          return [
            r.querySelector('#s').textContent,
            String(document.querySelector('#s')),
            String(h.querySelector('#s')),
            r.getElementById('s').textContent,
            slots[0].assignedNodes().map(n => n.textContent).join(','),
            slots[1].assignedElements().map(n => n.textContent).join(','),
            h.children[0].assignedSlot === slots[0],
            h.textContent.includes('hi'),
          ].join('|');
        })()"#,
    );
    assert_eq!(out, "hi|null|null|hi|T|light|true|false");
}

#[test]
fn retargeting_and_composed_path() {
    let mut rt = new_rt();
    let out = eval_str(
        &mut rt,
        r#"(() => {
          const h = document.getElementById('host');
          const r = h.attachShadow({mode: 'open'});
          r.innerHTML = '<button id="b">go</button>';
          const b = r.querySelector('#b');
          const seen = [];
          b.addEventListener('ping', e => seen.push('in:' + e.target.id));
          h.addEventListener('ping', e => seen.push('host:' + (e.target === h) + ':' + e.composedPath().length));
          document.addEventListener('ping', e => seen.push('doc:' + (e.target === h)));
          b.dispatchEvent(new CustomEvent('ping', {bubbles: true, composed: true}));
          const composedSeen = seen.join(';');
          seen.length = 0;
          b.dispatchEvent(new CustomEvent('ping', {bubbles: true, composed: false}));
          return composedSeen + '||' + seen.join(';') + '||' +
            (b.getRootNode() === r) + '|' + (b.getRootNode({composed: true}) === document) +
            '|' + b.isConnected + '|' + h.contains(b);
        })()"#,
    );
    assert_eq!(out, "in:b;host:true:7;doc:true||in:b||true|true|true|true");
}

#[test]
fn declarative_and_fragment() {
    let mut rt = new_rt();
    let out = eval_str(
        &mut rt,
        r#"(() => {
          const dsd = document.getElementById('dsd');
          const f = document.createDocumentFragment();
          f.innerHTML = '<b>1</b><b>2</b>';
          const d = document.createElement('div');
          d.appendChild(f);
          const h = document.createElement('div');
          h.innerHTML = '<template shadowrootmode="closed"><i id="x">y</i></template>';
          return [
            dsd.shadowRoot !== null,
            dsd.shadowRoot.querySelector('#in').textContent,
            String(dsd.querySelector('template')),
            d.innerHTML, f.childNodes.length,
            String(h.shadowRoot),
          ].join('|');
        })()"#,
    );
    assert_eq!(out, "true|dsd-body|null|<b>1</b><b>2</b>|0|null");
}
