// MutationObserver tests (M23).
//
// Each test builds a runtime from a small parsed HTML fixture,
// installs an observer, mutates the DOM, drains the job queue, and
// reads the records the callback collected. The `__summary` /
// `__calls` globals are written by the callbacks themselves, so the
// assertions below read plain JS values back through `eval`.
//
// Pattern: `BoaRuntime::new(&parse_document(HTML).document)` —
// the same shape as the CLI js fuzz harness
// (`crates/veyra-cli/src/js_fuzz.rs`).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"a\">hello</div><p id=\"b\">world</p></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "mutation_observer_test").expect("eval succeeds")
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_json(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(rt, &format!("JSON.stringify({expr})"))
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "mutation_observer_test")
        .unwrap_err()
        .to_string()
}

// §4.1 — childList appendChild: one record, correct target /
// addedNodes / previousSibling / nextSibling / null fields.
#[test]
fn childlist_appendchild_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const div = document.createElement('div');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type, tb: r.target === body,
    added: r.addedNodes.length, a0: r.addedNodes[0] === div,
    removed: r.removedNodes.length,
    prevB: r.previousSibling === document.getElementById('b'),
    nextNull: r.nextSibling === null,
    attrNull: r.attributeName === null,
    oldNull: r.oldValue === null,
    nsNull: r.attributeNamespace === null,
  });
});
obs.observe(body, { childList: true });
body.appendChild(div);
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","tb":true,"added":1,"a0":true,"removed":0,"prevB":true,"nextNull":true,"attrNull":true,"oldNull":true,"nsNull":true}]"#
    );
}

// §4.2 — the callback is NOT called synchronously; it fires after
// the job queue drains.
#[test]
fn callback_not_called_synchronously() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const obs = new MutationObserver(() => { __calls++; });
obs.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
}

// §1 proof — the observer job runs inside the `evaluate_js_awaited`
// drain. Boa's SimpleJobExecutor runs promise jobs before generic
// jobs in each iteration, so with a SINGLE await the callback runs
// in the same drain but after the await continuation settles the
// promise; with a SECOND await the callback has run before the
// function returns, i.e. before the promise settles.
#[test]
fn callback_runs_during_eval_awaited() {
    let mut rt = new_rt();
    // Single await: the promise settles with 'done', and the
    // callback has run by the time eval_awaited returns.
    let settled = rt
        .eval_awaited(
            r#"
globalThis.__calls = 0;
(async () => {
  const obs = new MutationObserver(() => { __calls++; });
  obs.observe(document.body, { childList: true });
  document.body.appendChild(document.createElement('span'));
  await Promise.resolve();
  return 'done';
})();
"#,
            "mutation_observer_test",
            None,
        )
        .expect("eval_awaited succeeds");
    assert_eq!(settled, JsValue::String("done".to_string()));
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);

    // Double await, in a FRESH runtime: the first script's observer
    // is still registered on the old runtime's document, so the two
    // parts must not share one.
    let mut rt = new_rt();
    let settled = rt
        .eval_awaited(
            r#"
globalThis.__calls = 0;
(async () => {
  const obs = new MutationObserver(() => { __calls++; });
  obs.observe(document.body, { childList: true });
  document.body.appendChild(document.createElement('span'));
  await Promise.resolve();
  await Promise.resolve();
  return __calls;
})();
"#,
            "mutation_observer_test",
            None,
        )
        .expect("eval_awaited succeeds");
    assert_eq!(settled, JsValue::Number(1.0));
}

// §4.3 — removeChild: removedNodes + siblings before removal.
#[test]
fn removechild_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const a = document.getElementById('a');
const b = document.getElementById('b');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type, tb: r.target === body,
    added: r.addedNodes.length,
    removed: r.removedNodes.length, r0: r.removedNodes[0] === a,
    prevNull: r.previousSibling === null,
    nextB: r.nextSibling === b,
  });
});
obs.observe(body, { childList: true });
body.removeChild(a);
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","tb":true,"added":0,"removed":1,"r0":true,"prevNull":true,"nextB":true}]"#
    );
}

// §4.4a — replaceChild: one merged record, added + removed.
#[test]
fn replacechild_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const a = document.getElementById('a');
const b = document.getElementById('b');
const em = document.createElement('em');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type,
    added: r.addedNodes.length, a0: r.addedNodes[0] === em,
    removed: r.removedNodes.length, r0: r.removedNodes[0] === a,
    prevNull: r.previousSibling === null,
    nextB: r.nextSibling === b,
  });
});
obs.observe(body, { childList: true });
body.replaceChild(em, a);
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","added":1,"a0":true,"removed":1,"r0":true,"prevNull":true,"nextB":true}]"#
    );
}

// §4.4b — insertBefore: positions after insertion.
#[test]
fn insertbefore_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const a = document.getElementById('a');
const b = document.getElementById('b');
const em = document.createElement('em');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type,
    added: r.addedNodes.length, a0: r.addedNodes[0] === em,
    removed: r.removedNodes.length,
    prevA: r.previousSibling === a,
    nextB: r.nextSibling === b,
  });
});
obs.observe(body, { childList: true });
body.insertBefore(em, b);
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","added":1,"a0":true,"removed":0,"prevA":true,"nextB":true}]"#
    );
}

// §4.5 — textContent setter: one merged record, old children in
// removedNodes, the new text node in addedNodes.
#[test]
fn textcontent_setter_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type, ta: r.target === a,
    added: r.addedNodes.length,
    addedData: r.addedNodes.length ? r.addedNodes[0].data : null,
    removed: r.removedNodes.length,
    removedData: r.removedNodes.length ? r.removedNodes[0].data : null,
  });
});
obs.observe(a, { childList: true });
a.textContent = 'new';
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","ta":true,"added":1,"addedData":"new","removed":1,"removedData":"hello"}]"#
    );
    // The setter really changed the text.
    assert_eq!(eval_str(&mut rt, "document.getElementById('a').textContent"), "new");
}

// §4.5 — empty value + no old children: no record at all.
#[test]
fn textcontent_empty_no_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const obs = new MutationObserver(() => { __calls++; });
const em = document.createElement('em');
document.body.appendChild(em);
obs.observe(em, { childList: true });
em.textContent = '';
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
}

// §4.6 — innerHTML setter: one merged record, fragment children
// in addedNodes, old children in removedNodes.
#[test]
fn innerhtml_setter_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({
    t: r.type,
    added: r.addedNodes.length,
    addedTags: r.addedNodes.length > 1 ? [r.addedNodes[0].nodeName, r.addedNodes[1].nodeName].join(',') : null,
    removed: r.removedNodes.length,
  });
});
obs.observe(body, { childList: true });
body.innerHTML = '<span>x</span><span>y</span>';
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","added":2,"addedTags":"SPAN,SPAN","removed":2}]"#
    );
}

// §4.7a — setAttribute without oldValue (default): oldValue null.
#[test]
fn attributes_set_without_oldvalue() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, ta: r.target === a, attr: r.attributeName, old: r.oldValue});
});
obs.observe(a, { attributes: true });
a.setAttribute('data-x', '1');
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"attributes","ta":true,"attr":"data-x","old":null}]"#
    );
}

// §4.7b — setAttribute with attributeOldValue: old value recorded.
#[test]
fn attributes_set_with_oldvalue() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, attr: r.attributeName, old: r.oldValue});
});
obs.observe(a, { attributes: true, attributeOldValue: true });
a.setAttribute('id', 'a2');
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"attributes","attr":"id","old":"a"}]"#
    );
}

// §4.7c — setting the same value records nothing.
#[test]
fn attributes_same_value_no_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const a = document.getElementById('a');
const obs = new MutationObserver(() => { __calls++; });
obs.observe(a, { attributes: true, attributeOldValue: true });
a.setAttribute('id', 'a');
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
}

// §4.7d — removeAttribute with oldValue.
#[test]
fn attributes_remove_with_oldvalue() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, attr: r.attributeName, old: r.oldValue});
});
obs.observe(a, { attributes: true, attributeOldValue: true });
a.removeAttribute('id');
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"attributes","attr":"id","old":"a"}]"#
    );
}

// §4.7e — attributeFilter: only listed attributes recorded.
#[test]
fn attributes_filter() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({attr: r.attributeName});
});
obs.observe(a, { attributes: true, attributeFilter: ['id'] });
a.setAttribute('class', 'x');
a.setAttribute('id', 'b2');
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_json(&mut rt, "__summary"), r#"[{"attr":"id"}]"#);
}

// §4.7f — attributes: false: no record.
#[test]
fn attributes_not_observed_no_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const a = document.getElementById('a');
const obs = new MutationObserver(() => { __calls++; });
obs.observe(a, { childList: true });
a.setAttribute('data-x', '1');
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
}

// §4.8 — characterData via the new `data` setter on a text node.
#[test]
fn characterdata_record() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const text = a.childNodes[0];
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, tt: r.target === text, old: r.oldValue});
});
obs.observe(text, { characterData: true, characterDataOldValue: true });
text.data = 'bye';
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"characterData","tt":true,"old":"hello"}]"#
    );
    assert_eq!(eval_str(&mut rt, "document.getElementById('a').childNodes[0].data"), "bye");
    assert_eq!(eval_str(&mut rt, "document.getElementById('a').textContent"), "bye");
}

// §4.8 — characterData without characterDataOldValue: oldValue null.
#[test]
fn characterdata_oldvalue_default_null() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const text = document.getElementById('a').childNodes[0];
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, old: r.oldValue});
});
obs.observe(text, { characterData: true });
text.data = 'bye';
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"characterData","old":null}]"#
    );
}

// §4.9a — subtree: a mutation in a descendant reaches an ancestor
// observer.
#[test]
fn subtree_reaches_descendant() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const obs = new MutationObserver(() => { __calls++; });
obs.observe(document.body, { childList: true, subtree: true });
document.getElementById('a').appendChild(document.createElement('em'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
}

// §4.9b — without subtree: a mutation in a descendant does not.
#[test]
fn no_subtree_ignores_descendant() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
const obs = new MutationObserver(() => { __calls++; });
obs.observe(document.body, { childList: true });
document.getElementById('a').appendChild(document.createElement('em'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
}

// §4.10 — takeRecords returns the pending records and empties the
// queue; the callback then receives nothing.
#[test]
fn take_records_empties_queue() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
globalThis.__obs = new MutationObserver(() => { __calls++; });
__obs.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
globalThis.__taken = __obs.takeRecords();
"#,
    );
    assert_eq!(eval_num(&mut rt, "__taken.length"), 1.0);
    assert_eq!(eval_str(&mut rt, "__taken[0].type"), "childList");
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
    assert_eq!(eval_num(&mut rt, "__obs.takeRecords().length"), 0.0);
}

// §4.11 — disconnect discards the pending queue and stops all
// future delivery.
#[test]
fn disconnect_stops_delivery() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__calls = 0;
globalThis.__obs = new MutationObserver(() => { __calls++; });
__obs.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
__obs.disconnect();
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
    assert_eq!(eval_num(&mut rt, "__obs.takeRecords().length"), 0.0);
    eval(
        &mut rt,
        "document.body.appendChild(document.createElement('em'));",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__calls"), 0.0);
}

// §4.12 — two observers on the same target both deliver; one
// observer on two targets delivers once with both records.
#[test]
fn two_observers_and_two_targets() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__c1 = 0; globalThis.__c2 = 0;
const o1 = new MutationObserver(() => { __c1++; });
const o2 = new MutationObserver(() => { __c2++; });
o1.observe(document.body, { childList: true });
o2.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__c1"), 1.0);
    assert_eq!(eval_num(&mut rt, "__c2"), 1.0);

    eval(
        &mut rt,
        r#"
globalThis.__c3calls = 0; globalThis.__c3recs = 0;
const o3 = new MutationObserver((recs) => { __c3calls++; __c3recs += recs.length; });
o3.observe(document.getElementById('a'), { childList: true });
o3.observe(document.getElementById('b'), { childList: true });
document.getElementById('a').appendChild(document.createElement('em'));
document.getElementById('b').appendChild(document.createElement('em'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__c3calls"), 1.0);
    assert_eq!(eval_num(&mut rt, "__c3recs"), 2.0);
}

// §4.13 — transient observers: a node detached from an observed
// subtree stays observed until its records are delivered.
#[test]
fn transient_observer_after_detach() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const body = document.body;
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({t: r.type, ta: r.target === a, added: r.addedNodes.length});
});
obs.observe(body, { childList: true, subtree: true });
body.removeChild(a);
a.appendChild(document.createElement('em'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"t":"childList","ta":false,"added":0},{"t":"childList","ta":true,"added":1}]"#
    );
}

// §4.14 — option validation: non-callable callback, empty options,
// non-Node target, non-object options all throw TypeError.
#[test]
fn option_validation_type_errors() {
    let mut rt = new_rt();
    assert!(eval_err(&mut rt, "new MutationObserver(42);").contains("TypeError"));
    assert!(eval_err(&mut rt, "new MutationObserver();").contains("TypeError"));
    eval(
        &mut rt,
        "globalThis.__obs = new MutationObserver(() => {});",
    );
    assert!(
        eval_err(&mut rt, "__obs.observe(document.body, {});").contains("TypeError")
    );
    assert!(
        eval_err(&mut rt, "__obs.observe('x', { childList: true });").contains("TypeError")
    );
    assert!(
        eval_err(&mut rt, "__obs.observe(document.body, 'yes');").contains("TypeError")
    );
}

// §4.15 — a throwing callback is recorded as a script error and
// does not block the other observer's delivery.
#[test]
fn throwing_callback_does_not_block_others() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__c2 = 0;
const o1 = new MutationObserver(() => { throw new Error('boom'); });
const o2 = new MutationObserver(() => { __c2++; });
o1.observe(document.body, { childList: true });
o2.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__c2"), 1.0);
    let errors = rt.script_errors();
    assert!(
        errors.iter().any(|e| e.message.contains("boom")),
        "expected a 'boom' script error, got: {errors:?}"
    );
}

// §4.16 — reentrancy: a callback that mutates gets a SECOND
// delivery with a DISJOINT record set, in the same drain (Boa's
// job executor drains until empty).
#[test]
fn reentrant_mutation_second_delivery() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__invocations = [];
const body = document.body;
const obs = new MutationObserver((recs) => {
  __invocations.push(recs.length);
  if (__invocations.length === 1) {
    body.appendChild(document.createElement('em'));
  }
});
obs.observe(body, { childList: true });
body.appendChild(document.createElement('span'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_json(&mut rt, "__invocations"), "[1,1]");
}

// §4.17a — merging: two appendChild in one checkpoint become ONE
// record with both nodes.
#[test]
fn merging_childlist_appends() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({added: r.addedNodes.length, removed: r.removedNodes.length});
});
obs.observe(document.body, { childList: true });
document.body.appendChild(document.createElement('span'));
document.body.appendChild(document.createElement('em'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"added":2,"removed":0}]"#
    );
}

// §4.17b — merging: two setAttribute in one checkpoint become ONE
// record with the FIRST oldValue.
#[test]
fn merging_attribute_sets_first_oldvalue() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
globalThis.__summary = [];
const a = document.getElementById('a');
const obs = new MutationObserver((recs) => {
  for (const r of recs) __summary.push({attr: r.attributeName, old: r.oldValue});
});
obs.observe(a, { attributes: true, attributeOldValue: true });
a.setAttribute('id', 'x1');
a.setAttribute('id', 'x2');
"#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_json(&mut rt, "__summary"),
        r#"[{"attr":"id","old":"a"}]"#
    );
}

// Prototype wiring: the constructor is a function, its prototype
// carries observe/disconnect/takeRecords, and instances are
// `instanceof MutationObserver`.
#[test]
fn prototype_wiring() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "typeof MutationObserver === 'function' && typeof MutationObserver.prototype.observe === 'function' && typeof MutationObserver.prototype.disconnect === 'function' && typeof MutationObserver.prototype.takeRecords === 'function'"
    ));
    assert!(eval_bool(
        &mut rt,
        "new MutationObserver(() => {}) instanceof MutationObserver"
    ));
    // `MutationRecord` is an interface, not a constructible class.
    assert!(eval_bool(&mut rt, "typeof MutationRecord === 'undefined'"));
}
