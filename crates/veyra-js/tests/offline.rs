// M218 offline emulation: navigator.onLine + online/offline events.
#![cfg(feature = "js")]
use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue { rt.eval(src, "test").expect("eval") }

#[test]
fn online_default_and_toggle_events() {
    let mut doc = parse_document("<!doctype html><body></body>").document;
    doc.url = Some("http://127.0.0.1/".to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime");
    assert_eq!(eval(&mut rt, "navigator.onLine"), JsValue::Bool(true));
    eval(&mut rt, "window.__ev=[]; addEventListener('offline',()=>__ev.push('off')); addEventListener('online',()=>__ev.push('on')); 0");
    rt.set_offline(true);
    assert!(rt.is_offline());
    assert_eq!(eval(&mut rt, "navigator.onLine"), JsValue::Bool(false));
    rt.set_offline(true); // no change, no second event
    rt.set_offline(false);
    assert_eq!(eval(&mut rt, "navigator.onLine"), JsValue::Bool(true));
    assert_eq!(eval(&mut rt, "__ev.join(',')"), JsValue::String("off,on".to_string()));
}
