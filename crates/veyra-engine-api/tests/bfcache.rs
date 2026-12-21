//! M181: bfcache Tier 1 — park/restore (Document, TabJs) per
//! history entry, cap 2/tab LRU, pagehide/pageshow +
//! PageTransitionEvent, reload always fresh.

use veyra_engine_api::{Config, Engine, JsValue};

fn page(marker: &str) -> String {
    format!(
        "data:text/html,<title>Page {marker}</title><input id=f>\
         <script>window.__runs=(window.__runs||0)+1;window.__log=[];\
         addEventListener('pageshow',e=>__log.push('pageshow:'+e.persisted));\
         addEventListener('pagehide',e=>__log.push('pagehide:'+e.persisted));\
         addEventListener('popstate',()=>__log.push('popstate'));</script>"
    )
}

fn eval(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        Ok(JsValue::Number(n)) => format!("{n}"),
        other => panic!("evaluate {expr}: {other:?}"),
    }
}

#[test]
#[cfg(feature = "js")]
fn back_forward_restores_live_state() {
    let mut engine = Engine::new(Config::default());
    let tab = engine.browser().active_tab().id;
    engine.navigate(&page("A")).unwrap();
    assert_eq!(eval(&mut engine, "__log.join(',')"), "pageshow:false");
    eval(&mut engine, "__state=42;document.getElementById('f').value='typed';'ok'");
    engine.navigate(&page("B")).unwrap();
    eval(&mut engine, "__state='bee';'ok'");

    // Back: A returns live — state, form value, one script run.
    assert_eq!(engine.navigate_to_history_entry(tab, 1).unwrap(), "Page A");
    assert_eq!(
        eval(&mut engine, "[__state,__runs,document.getElementById('f').value].join('|')"),
        "42|1|typed"
    );
    assert_eq!(
        eval(&mut engine, "__log.join(',')"),
        "pageshow:false,pagehide:true,popstate,pageshow:true"
    );

    // Forward: B returns live too.
    assert_eq!(engine.navigate_to_history_entry(tab, 2).unwrap(), "Page B");
    assert_eq!(eval(&mut engine, "[__state,__runs].join('|')"), "bee|1");
}

#[test]
#[cfg(feature = "js")]
fn reload_is_always_fresh() {
    let mut engine = Engine::new(Config::default());
    let tab = engine.browser().active_tab().id;
    engine.navigate(&page("A")).unwrap();
    eval(&mut engine, "__state=42;'ok'");
    engine.navigate(&page("B")).unwrap();
    engine.navigate_to_history_entry(tab, 1).unwrap();
    assert_eq!(eval(&mut engine, "__state"), "42");
    // Reload the restored page: fresh realm, state gone.
    engine.reload_with_loader("loader-test".to_string()).unwrap();
    assert_eq!(
        eval(&mut engine, "[typeof __state,__runs,__log.join(',')].join('|')"),
        "undefined|1|pageshow:false"
    );
}

#[test]
#[cfg(feature = "js")]
fn cap_evicts_oldest_to_reload() {
    let mut engine = Engine::new(Config::default());
    let tab = engine.browser().active_tab().id;
    // blank(0) A(1) B(2) C(3) D(4): parking C evicts A (cap 2).
    for m in ["A", "B", "C", "D"] {
        engine.navigate(&page(m)).unwrap();
        if m == "A" {
            eval(&mut engine, "__state='aa';'ok'");
        }
    }
    engine.navigate_to_history_entry(tab, 3).unwrap(); // C restore
    engine.navigate_to_history_entry(tab, 2).unwrap(); // B restore
    assert_eq!(eval(&mut engine, "document.title"), "Page B");
    // A was evicted: honest reload, state gone, pageshow false.
    engine.navigate_to_history_entry(tab, 1).unwrap();
    assert_eq!(
        eval(&mut engine, "[document.title,typeof __state,__log.join(',')].join('|')"),
        "Page A|undefined|popstate,pageshow:false"
    );
}

#[test]
#[cfg(feature = "js")]
fn page_transition_event_constructor() {
    let mut engine = Engine::new(Config::default());
    engine.navigate(&page("A")).unwrap();
    assert_eq!(
        eval(
            &mut engine,
            "[new PageTransitionEvent('pageshow',{persisted:true}).persisted,\
              new PageTransitionEvent('pagehide').persisted,\
              new PageTransitionEvent('pageshow') instanceof Event].join('|')"
        ),
        "true|false|true"
    );
}
