// IndexedDB bindings tests (M51).
//
// The idb hook is installed manually over a shared `IdbMaps` —
// the same wiring `Engine::setup_js_for` does (one maps per
// engine, hook capturing the tab's context id). Two runtimes
// sharing one maps simulate reload (new realm, same stores);
// two hooks with different context ids simulate the
// isolation boundary. Async requests are awaited through the
// promise wrapper `req` + `eval_awaited` (the completion jobs
// drain inside it, M23 pattern). All expected strings are
// hand-computed from the §1 rules in `docs/M51_PLAN.md`.

#![cfg(feature = "js")]

use std::cell::RefCell;
use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, IdbHook, IdbMaps, IdbOrigin, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";

/// Wrap an `IDBRequest` in a promise (the driver's
/// `_idbRequestToPromise` shape, minus the driver's error
/// formatting).
const REQ_HELPER: &str = r#"
function req(r){return new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(new Error(String(r.error)));});}
function reqErr(r){return new Promise((res)=>{r.onsuccess=()=>res('ok:'+JSON.stringify(r.result));r.onerror=()=>res('err:'+r.error.name+': '+r.error.message);});}
"#;

fn new_rt(url: &str, maps: &Rc<RefCell<IdbMaps>>, ctx_id: &str) -> BoaRuntime {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(url.to_string());
    let maps2 = maps.clone();
    let ctx_id = ctx_id.to_string();
    let hook: IdbHook = Rc::new(move |origin| IdbOrigin {
        maps: maps2.clone(),
        context: ctx_id.clone(),
        origin: origin.to_string(),
    });
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_idb_hook(hook);
    rt.eval(REQ_HELPER, "idb_test").expect("helper installs");
    rt
}

fn awaited(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval_awaited(src, "idb_test", None).expect("eval_awaited succeeds")
}

fn awaited_str(rt: &mut BoaRuntime, src: &str) -> String {
    match awaited(rt, src) {
        JsValue::String(s) => s,
        other => panic!("{src} is not a string: {other:?}"),
    }
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "idb_test").unwrap_err().to_string()
}

// §1 — open + create store + add/get round-trip.
#[test]
fn idb_open_add_get_roundtrip() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t1', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1', {keyPath: 'id'}); };
            const db = await req(open);
            const tx = db.transaction('s1', 'readwrite');
            await req(tx.objectStore('s1').add({id: 1, name: 'one'}));
            await req(tx.objectStore('s1').add({id: 2, name: 'two'}));
            const got = await req(db.transaction('s1').objectStore('s1').get(2));
            return JSON.stringify(got);
        })()"#,
    );
    assert_eq!(out, r#"{"id":2,"name":"two"}"#);
}

// §1 — databases() lists the db with the right version.
#[test]
fn idb_databases_lists_version() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t2', 3);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            db.close();
            const list = await indexedDB.databases();
            return JSON.stringify(list);
        })()"#,
    );
    assert_eq!(out, r#"[{"name":"t2","version":3}]"#);
}

// §1 — deleteDatabase removes it; a fresh open fires
// upgradeneeded again.
#[test]
fn idb_delete_database() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t3', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            (await req(open)).close();
            await req(indexedDB.deleteDatabase('t3'));
            const after = await indexedDB.databases();
            let fired = {v: false};
            const open2 = indexedDB.open('t3', 1);
            open2.onupgradeneeded = () => { fired.v = true; };
            (await req(open2)).close();
            return JSON.stringify(after) + '|' + fired.v;
        })()"#,
    );
    assert_eq!(out, "[]|true");
}

// §1 — version bump fires upgradeneeded with old/new versions.
#[test]
fn idb_version_bump_upgradeneeded() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const o1 = indexedDB.open('t4', 1);
            o1.onupgradeneeded = () => { o1.result.createObjectStore('s1'); };
            (await req(o1)).close();
            let seen = {};
            const o2 = indexedDB.open('t4', 2);
            o2.onupgradeneeded = (e) => { seen = {old: e.oldVersion, now: e.newVersion}; o2.result.createObjectStore('s2'); };
            const db = await req(o2);
            return JSON.stringify(seen) + '|' + JSON.stringify([...db.objectStoreNames]) + '|' + db.version;
        })()"#,
    );
    assert_eq!(out, r#"{"old":1,"now":2}|["s1","s2"]|2"#);
}

// §1 — getAllKeys + get return written records.
#[test]
fn idb_get_all_keys_and_get() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t5', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            const tx = db.transaction('s1', 'readwrite');
            const st = tx.objectStore('s1');
            await req(st.add('a', 10));
            await req(st.add('b', 20));
            await req(st.add('c', 30));
            const keys = await req(db.transaction('s1').objectStore('s1').getAllKeys());
            const vals = await req(db.transaction('s1').objectStore('s1').getAll());
            return JSON.stringify(keys) + '|' + JSON.stringify(vals);
        })()"#,
    );
    assert_eq!(out, "[10,20,30]|[\"a\",\"b\",\"c\"]");
}

// §1 — same context: visible from a second tab (new realm);
// different context: invisible.
#[test]
fn idb_context_isolation() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt1 = new_rt("http://127.0.0.1:9001/", &maps, "default");
    awaited_str(
        &mut rt1,
        r#"(async () => {
            const open = indexedDB.open('t6', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            (await req(open)).close();
            return 'ok';
        })()"#,
    );
    // Same context, second runtime (second tab / reload).
    let mut rt2 = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let same = awaited_str(
        &mut rt2,
        "indexedDB.databases().then(l => JSON.stringify(l))",
    );
    assert_eq!(same, r#"[{"name":"t6","version":1}]"#);
    // Different context: nothing.
    let mut rt3 = new_rt("http://127.0.0.1:9001/", &maps, "ctx-2");
    let other = awaited_str(
        &mut rt3,
        "indexedDB.databases().then(l => JSON.stringify(l))",
    );
    assert_eq!(other, "[]");
    // Different origin, same context: nothing.
    let mut rt4 = new_rt("http://127.0.0.1:9002/", &maps, "default");
    let other_origin = awaited_str(
        &mut rt4,
        "indexedDB.databases().then(l => JSON.stringify(l))",
    );
    assert_eq!(other_origin, "[]");
}

// §1 — open with a LOWER version -> error event (VersionError).
#[test]
fn idb_lower_version_errors() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const o1 = indexedDB.open('t7', 5);
            o1.onupgradeneeded = () => { o1.result.createObjectStore('s1'); };
            (await req(o1)).close();
            return await reqErr(indexedDB.open('t7', 2));
        })()"#,
    );
    assert!(out.starts_with("err:VersionError:"), "got {out}");
}

// §1 — the request is "pending" synchronously after open()
// returns (Gate 2 checks this shape too).
#[test]
fn idb_request_pending_synchronously() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const r = indexedDB.open('t8', 1);
            const sync = r.readyState + '|' + (r.result === undefined);
            r.onupgradeneeded = () => { r.result.createObjectStore('s1'); };
            const db = await req(r);
            return sync + '|' + r.readyState + '|' + (db.name === 't8');
        })()"#,
    );
    assert_eq!(out, "pending|true|done|true");
}

// §1 — add with a duplicate key -> error event
// (ConstraintError); the first record survives.
#[test]
fn idb_add_duplicate_errors() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t9', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            const st = db.transaction('s1', 'readwrite').objectStore('s1');
            await req(st.add('first', 1));
            const dup = await reqErr(st.add('second', 1));
            const kept = await req(db.transaction('s1').objectStore('s1').get(1));
            return dup + '|' + kept;
        })()"#,
    );
    assert_eq!(out, "err:ConstraintError: A record with this key already exists|first");
}

// Tier 2 — put / delete / clear / count.
#[test]
fn idb_put_delete_clear_count() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t10', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            const rw = () => db.transaction('s1', 'readwrite').objectStore('s1');
            const ro = () => db.transaction('s1').objectStore('s1');
            await req(rw().put('v1', 1));
            await req(rw().put('v2', 1));
            const overwritten = await req(ro().get(1));
            await req(rw().add('x', 2));
            await req(rw().add('y', 3));
            const c1 = await req(ro().count());
            await req(rw().delete(2));
            const c2 = await req(ro().count());
            await req(rw().clear());
            const c3 = await req(ro().count());
            return overwritten + '|' + c1 + '|' + c2 + '|' + c3;
        })()"#,
    );
    assert_eq!(out, "v2|3|2|0");
}

// Tier 2 — IDBKeyRange + cursor walk order.
#[test]
fn idb_keyrange_cursor() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t11', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            const st = db.transaction('s1', 'readwrite').objectStore('s1');
            for (const k of [1,2,3,4,5]) await req(st.add('v'+k, k));
            const range = IDBKeyRange.bound(2, 4);
            const cursorReq = db.transaction('s1').objectStore('s1').openCursor(range);
            const seen = [];
            await new Promise((res, rej) => {
                cursorReq.onsuccess = () => {
                    const c = cursorReq.result;
                    if (c) { seen.push(c.key + '=' + c.value); c.continue(); }
                    else res();
                };
                cursorReq.onerror = () => rej(new Error(String(cursorReq.error)));
            });
            const only = IDBKeyRange.only(3);
            const one = await req(db.transaction('s1').objectStore('s1').getAll(only));
            return seen.join(',') + '|' + JSON.stringify(one);
        })()"#,
    );
    assert_eq!(out, "2=v2,3=v3,4=v4|[\"v3\"]");
}

// Tier 2 — createIndex + index reads.
#[test]
fn idb_index_reads() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t12', 1);
            open.onupgradeneeded = () => {
                const s = open.result.createObjectStore('s1', {keyPath: 'id'});
                s.createIndex('byName', 'name', {unique: true});
            };
            const db = await req(open);
            const st = db.transaction('s1', 'readwrite').objectStore('s1');
            await req(st.add({id: 1, name: 'amy'}));
            await req(st.add({id: 2, name: 'bob'}));
            const ro = db.transaction('s1').objectStore('s1');
            const idx = ro.index('byName');
            const byName = await req(idx.get('bob'));
            const keys = await req(idx.getAllKeys());
            const names = JSON.stringify([...ro.indexNames]);
            return JSON.stringify(byName) + '|' + JSON.stringify(keys) + '|' + names + '|' + idx.keyPath + '|' + idx.unique + '|' + idx.multiEntry;
        })()"#,
    );
    assert_eq!(out, r#"{"id":2,"name":"bob"}|[1,2]|["byName"]|name|true|false"#);
}

// Tier 2 — transaction.oncomplete fires after the last success.
#[test]
fn idb_transaction_oncomplete() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('t13', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1'); };
            const db = await req(open);
            const order = [];
            const tx = db.transaction('s1', 'readwrite');
            const done = new Promise((res) => { tx.oncomplete = () => { order.push('complete'); res(); }; });
            const st = tx.objectStore('s1');
            await req(st.add('a', 1));
            order.push('added');
            await done;
            return order.join(',');
        })()"#,
    );
    assert_eq!(out, "added,complete");
}

// §1 — opaque origin throws on access.
#[test]
fn idb_opaque_origin_throws() {
    let mut rt = BoaRuntime::new_empty().expect("runtime builds");
    let err = eval_err(&mut rt, "indexedDB");
    assert!(err.contains("SecurityError"), "got {err}");
}

// §1 — no hook throws on access (never a fake empty factory).
#[test]
fn idb_no_hook_throws() {
    let mut doc = parse_document(HTML).document;
    doc.url = Some("http://127.0.0.1:9001/".to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    let err = eval_err(&mut rt, "indexedDB");
    assert!(err.contains("no storage hook"), "got {err}");
}

// The driver's restore prologue, verbatim shape: databases()
// -> deleteDatabase (NOT awaited) -> open + upgradeneeded
// creates store + index -> add records -> close; then the
// collect shape: open (no version) -> objectStoreNames spread
// -> getAllKeys + get -> indexNames + index(name).
#[test]
fn idb_driver_restore_and_collect_shape() {
    let maps = Rc::new(RefCell::new(IdbMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, "default");
    // Seed a db the way a previous session would have.
    awaited_str(
        &mut rt,
        r#"(async () => {
            const open = indexedDB.open('seed', 1);
            open.onupgradeneeded = () => { open.result.createObjectStore('s1', {keyPath: 'id'}); };
            const db = await req(open);
            await req(db.transaction('s1', 'readwrite').objectStore('s1').add({id: 1, v: 'a'}));
            db.close();
            return 'seeded';
        })()"#,
    );
    // Restore prologue.
    let out = awaited_str(
        &mut rt,
        r#"(async () => {
            const existing = await indexedDB.databases();
            for (const {name} of existing) indexedDB.deleteDatabase(name);
            const state = {name: 'restored', version: 2, stores: [{name: 'items', keyPath: 'id', autoIncrement: false, indexes: [{name: 'byV', keyPath: 'v', unique: false, multiEntry: false}]}], records: [{store: 'items', value: {id: 7, v: 'x'}}]};
            const open = indexedDB.open(state.name, state.version);
            open.onupgradeneeded = () => {
                const db = open.result;
                for (const s of state.stores) {
                    const store = db.createObjectStore(s.name, {keyPath: s.keyPath, autoIncrement: s.autoIncrement});
                    for (const ix of s.indexes) store.createIndex(ix.name, ix.keyPath, {unique: ix.unique, multiEntry: ix.multiEntry});
                }
            };
            const db = await req(open);
            if (db.objectStoreNames.length === 0) return 'no-stores';
            const tx = db.transaction([...db.objectStoreNames], 'readwrite');
            // The driver's exact shape: add(value, key) with
            // `key` undefined for keyPath stores (collect only
            // records a key when keyPath is null).
            for (const rec of state.records) await req(tx.objectStore(rec.store).add(rec.value, rec.key));
            db.close();
            return 'restored';
        })()"#,
    );
    assert_eq!(out, "restored");
    // Collect shape.
    let collected = awaited_str(
        &mut rt,
        r#"(async () => {
            const dbs = await indexedDB.databases();
            const out = [];
            for (const {name} of dbs) {
                const db = await req(indexedDB.open(name));
                const stores = [...db.objectStoreNames];
                for (const s of stores) {
                    const st = db.transaction(s).objectStore(s);
                    const keys = await req(st.getAllKeys());
                    const vals = [];
                    for (const k of keys) vals.push(await req(st.get(k)));
                    const idxNames = [...st.indexNames];
                    const idxInfo = idxNames.map(n => { const ix = st.index(n); return [ix.name, ix.keyPath, ix.multiEntry, ix.unique].join(':'); });
                    out.push(name + ':' + s + ':' + JSON.stringify(vals) + ':' + idxInfo.join(','));
                }
                db.close();
            }
            return out.join('|');
        })()"#,
    );
    assert_eq!(
        collected,
        r#"restored:items:[{"id":7,"v":"x"}]:byV:v:false:false"#
    );
}
