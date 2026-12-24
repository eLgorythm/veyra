// Constraint validation Tier 1 tests (M237).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = r#"<!doctype html><html><head><title>t</title></head><body>
<form id="f" action="/go">
  <input id="req" name="req" required>
  <input id="email" name="email" type="email">
  <input id="url" name="url" type="url">
  <input id="pat" name="pat" pattern="[0-9]{3}">
  <input id="num" name="num" type="number" min="2" max="10" step="2">
  <input id="date" name="date" type="date" min="2026-01-10" max="2026-01-20">
  <input id="len" name="len" minlength="3" maxlength="5">
  <input id="cb" name="cb" type="checkbox" required>
  <input id="r1" name="r" type="radio" value="1" required>
  <input id="r2" name="r" type="radio" value="2">
  <select id="sel" name="sel" required>
    <option value="">pick</option><option value="a">A</option>
  </select>
  <textarea id="ta" name="ta" required></textarea>
  <input id="hid" type="hidden" required>
  <input id="dis" required disabled>
  <input id="ro" required readonly>
  <button id="btn" type="button">b</button>
  <button id="sub" type="submit">go</button>
  <fieldset id="fs"><input id="infs" required></fieldset>
  <output id="out"></output>
</form>
<form id="nv" action="/go" novalidate><input id="nvreq" required></form>
</body></html>"#;

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match rt.eval(expr, "form_validation_test").expect("eval succeeds") {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

#[test]
fn value_missing_and_barred() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const r=document.getElementById('req'); return r.willValidate && r.validity.valueMissing && !r.validity.valid && r.validationMessage.length>0 && r.validity instanceof ValidityState; })()"));
    assert!(eval_bool(&mut rt, "(() => { const r=document.getElementById('req'); r.value='x'; return r.validity.valid && r.checkValidity() && r.validationMessage===''; })()"));
    // Barred: hidden / disabled / readonly / button-type / fieldset / output.
    assert!(eval_bool(&mut rt, "!document.getElementById('hid').willValidate && !document.getElementById('hid').validity.valueMissing"));
    assert!(eval_bool(&mut rt, "!document.getElementById('dis').willValidate && document.getElementById('dis').checkValidity() && document.getElementById('dis').validationMessage===''"));
    assert!(eval_bool(&mut rt, "!document.getElementById('ro').willValidate"));
    assert!(eval_bool(&mut rt, "!document.getElementById('btn').willValidate && document.getElementById('sub').willValidate && document.getElementById('sub').validity.valid"));
    assert!(eval_bool(&mut rt, "(() => { const fs=document.getElementById('fs'); return fs instanceof HTMLFieldSetElement && !fs.willValidate && fs.validity.valid && fs.checkValidity(); })()"));
    assert!(eval_bool(&mut rt, "!document.getElementById('out').willValidate && document.getElementById('out').validity.valid"));
    // Disabled fieldset bars descendants.
    assert!(eval_bool(&mut rt, "(() => { const fs=document.getElementById('fs'); fs.disabled=true; const barred=!document.getElementById('infs').willValidate; fs.disabled=false; return barred && document.getElementById('infs').willValidate; })()"));
}

#[test]
fn checkbox_radio_select_textarea_missing() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.getElementById('cb').validity.valueMissing"));
    assert!(eval_bool(&mut rt, "(() => { const cb=document.getElementById('cb'); cb.checked=true; return cb.validity.valid; })()"));
    // Radio group: one required, none checked → group suffers;
    // checking any member clears it.
    assert!(eval_bool(&mut rt, "document.getElementById('r1').validity.valueMissing && document.getElementById('r2').validity.valueMissing"));
    assert!(eval_bool(&mut rt, "(() => { document.getElementById('r2').checked=true; return document.getElementById('r1').validity.valid && document.getElementById('r2').validity.valid; })()"));
    assert!(eval_bool(&mut rt, "document.getElementById('sel').validity.valueMissing"));
    assert!(eval_bool(&mut rt, "(() => { const s=document.getElementById('sel'); s.value='a'; return s.validity.valid; })()"));
    assert!(eval_bool(&mut rt, "document.getElementById('ta').validity.valueMissing"));
}

#[test]
fn type_pattern_length() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const e=document.getElementById('email'); e.value='nope'; const bad=e.validity.typeMismatch; e.value='a@b.co'; return bad && e.validity.valid; })()"));
    assert!(eval_bool(&mut rt, "(() => { const u=document.getElementById('url'); u.value='example.com'; const bad=u.validity.typeMismatch; u.value='https://example.com/x'; return bad && u.validity.valid; })()"));
    assert!(eval_bool(&mut rt, "(() => { const p=document.getElementById('pat'); p.value='12'; const bad=p.validity.patternMismatch; p.value='123'; const good=p.validity.valid; p.value='1234'; return bad && good && p.validity.patternMismatch; })()"));
    // Invalid pattern imposes no constraint.
    assert!(eval_bool(&mut rt, "(() => { const p=document.getElementById('pat'); p.setAttribute('pattern','['); p.value='anything'; return !p.validity.patternMismatch; })()"));
    assert!(eval_bool(&mut rt, "(() => { const l=document.getElementById('len'); l.value='ab'; const short=l.validity.tooShort; l.value='abcdef'; const long=l.validity.tooLong; l.value='abcd'; return short && long && l.validity.valid; })()"));
    // Empty is not tooShort.
    assert!(eval_bool(&mut rt, "(() => { const l=document.getElementById('len'); l.value=''; return l.validity.valid; })()"));
}

#[test]
fn range_step_bad_input() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const n=document.getElementById('num'); n.value='1'; const under=n.validity.rangeUnderflow; n.value='12'; const over=n.validity.rangeOverflow; n.value='5'; const step=n.validity.stepMismatch; n.value='6'; return under && over && step && n.validity.valid; })()"));
    assert!(eval_bool(&mut rt, "(() => { const d=document.getElementById('date'); d.value='2026-01-05'; const under=d.validity.rangeUnderflow; d.value='2026-01-25'; const over=d.validity.rangeOverflow; d.value='2026-01-15'; const good=d.validity.valid; d.value='not-a-date'; return under && over && good && d.validity.badInput; })()"));
}

#[test]
fn custom_validity_and_invalid_event() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const r=document.getElementById('req'); r.value='x'; r.setCustomValidity('nope'); const bad=r.validity.customError && !r.validity.valid && r.validationMessage==='nope'; let fired=0; r.addEventListener('invalid',e=>{fired++; e.preventDefault();}); const check=r.checkValidity(); r.setCustomValidity(''); return bad && !check && fired===1 && r.validity.valid && r.checkValidity(); })()"));
    // reportValidity focuses the control when not canceled.
    assert!(eval_bool(&mut rt, "(() => { const e=document.getElementById('email'); e.value='bad'; const ok=e.reportValidity(); return !ok && document.activeElement===e; })()"));
}

#[test]
fn form_level_validation() {
    let mut rt = new_rt();
    // Many invalid controls: form check fires invalid at each.
    assert!(eval_bool(&mut rt, "(() => { const f=document.getElementById('f'); let fired=[]; f.addEventListener('invalid',e=>fired.push(e.target.id),true); const ok=f.checkValidity(); return !ok && fired.includes('req') && fired.includes('cb') && fired.includes('sel') && !fired.includes('hid') && !fired.includes('dis'); })()"));
    assert!(eval_bool(&mut rt, "document.getElementById('f').noValidate===false && document.getElementById('nv').noValidate===true"));
    assert!(eval_bool(&mut rt, "(() => { const f=document.getElementById('nv'); f.noValidate=false; return !f.hasAttribute('novalidate'); })()"));
    assert!(eval_bool(&mut rt, "document.getElementById('sub').formNoValidate===false"));
}
