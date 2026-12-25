// Gate M242 (Puppeteer BiDi): interface registry / instanceof
// chains (EventTarget-Node-Element/CharacterData/Text/Comment/
// Attr/DocumentType/Document/HTMLDocument/ShadowRoot),
// constructible vs illegal per verification table, live
// getComputedStyle CSSStyleProperties, classList DOMTokenList,
// attributes NamedNodeMap + real Attr, prototype descriptors,
// receiver brand checks, IDB* globals + IDBKeyRange statics/
// includes + IDBVersionChangeEvent, worker realm registry.
// Twin: playwright-m242-registry.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body><p>HelloGateWorld</p></body>`;
const workerJs = `self.onmessage = () => {
  const et = new EventTarget();
  let fired = 0;
  et.addEventListener('p', () => { fired++; });
  et.dispatchEvent(new Event('p'));
  const d = Object.getOwnPropertyDescriptor(Event, 'prototype');
  self.postMessage('et:' + typeof EventTarget + ',' + (et instanceof EventTarget)
    + ',' + (fired === 1) + ',' + (d && d.writable === false && d.configurable === false)
    + ',node:' + typeof Node
    + ',event:' + (new CustomEvent('x') instanceof Event));
};
`;
const srv = http.createServer((req, res) => {
  if (req.url === '/w242.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end(workerJs);
  } else {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    res.end(pageHtml);
  }
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m242] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 chain EventTarget/Node/Element/HTMLElement/Document', async () => ev(() => {
    const o = {};
    const el = document.createElement('div');
    o.el = [el instanceof EventTarget, el instanceof Node, el instanceof Element,
      el instanceof HTMLElement, el instanceof HTMLDivElement].join(',');
    o.doc = [document instanceof HTMLDocument, document instanceof Document,
      document instanceof Node, document instanceof EventTarget,
      Object.prototype.toString.call(document)].join(',');
    const frag = document.createDocumentFragment();
    o.frag = [frag instanceof DocumentFragment, frag instanceof Node,
      frag instanceof EventTarget].join(',');
    const host = document.createElement('div');
    const shadow = host.attachShadow({ mode: 'open' });
    o.shadow = [shadow instanceof ShadowRoot, shadow instanceof DocumentFragment,
      shadow instanceof Node, shadow instanceof EventTarget].join(',');
    o.ctorChain = [
      Object.getPrototypeOf(Node) === EventTarget,
      Object.getPrototypeOf(Element) === Node,
      Object.getPrototypeOf(HTMLElement) === Element,
      Object.getPrototypeOf(HTMLInputElement) === HTMLElement,
      Object.getPrototypeOf(HTMLVideoElement) === HTMLMediaElement,
      Object.getPrototypeOf(HTMLDocument) === Document,
      Object.getPrototypeOf(ShadowRoot) === DocumentFragment,
      Object.getPrototypeOf(Text) === CharacterData,
      Object.getPrototypeOf(CharacterData) === Node,
    ].join(',');
    o.protoChain = [
      Object.getPrototypeOf(Node.prototype) === EventTarget.prototype,
      Object.getPrototypeOf(Element.prototype) === Node.prototype,
      Object.getPrototypeOf(Text.prototype) === CharacterData.prototype,
      Object.getPrototypeOf(HTMLDocument.prototype) === Document.prototype,
    ].join(',');
    const ok = o.el === 'true,true,true,true,true'
      && o.doc === 'true,true,true,true,[object HTMLDocument]'
      && o.frag === 'true,true,true' && o.shadow === 'true,true,true,true'
      && o.ctorChain === 'true,true,true,true,true,true,true,true,true'
      && o.protoChain === 'true,true,true,true';
    return { ok, o };
  }));

  await runCheck('2 CharacterData/Text/Comment/DocumentType constructible vs illegal', async () => ev(() => {
    const o = {};
    const t = new Text('hello');
    o.text = [t instanceof Text, t instanceof CharacterData, t instanceof Node,
      t instanceof EventTarget, t.data, t.nodeType, t.nodeName,
      t.ownerDocument === document,
      Object.prototype.toString.call(t)].join(',');
    const c = new Comment('note');
    o.comment = [c instanceof Comment, c instanceof CharacterData, c.data, c.nodeType].join(',');
    o.emptyText = new Text().data === '';
    const host = document.createElement('div');
    host.appendChild(t);
    t.appendData('!');
    o.appended = host.textContent;
    const dt = document.doctype;
    o.doctype = dt ? [dt instanceof DocumentType, dt instanceof Node,
      dt instanceof EventTarget, dt.name, dt.nodeType,
      Object.prototype.toString.call(dt)].join(',') : 'no-doctype';
    const illegal = [];
    for (const [name, C] of [['CharacterData', CharacterData], ['Attr', Attr],
      ['DocumentType', DocumentType], ['Node', Node], ['Element', Element],
      ['HTMLElement', HTMLElement], ['ShadowRoot', ShadowRoot],
      ['HTMLDocument', HTMLDocument], ['HTMLInputElement', HTMLInputElement]]) {
      let r;
      try { new C(); r = 'no-throw'; } catch (e) { r = e.name; }
      let r2;
      try { C(); r2 = 'no-throw'; } catch (e) { r2 = e.name; }
      illegal.push(name + ':' + r + '/' + r2);
    }
    o.illegal = illegal.join(' ');
    const ok = o.text === 'true,true,true,true,hello,3,#text,true,[object Text]'
      && o.comment === 'true,true,note,8' && o.emptyText === true
      && o.appended === 'hello!'
      && o.doctype === 'true,true,true,html,10,[object DocumentType]'
      && illegal.every(x => x.endsWith(':TypeError/TypeError'));
    return { ok, o };
  }));

  await runCheck('3 Document/DocumentFragment/EventTarget constructible, illegal batch', async () => ev(() => {
    const o = {};
    const d = new Document();
    o.doc = [d instanceof Document, d instanceof HTMLDocument, d instanceof Node,
      d instanceof EventTarget, d.nodeType, d.childNodes.length,
      Object.prototype.toString.call(d)].join(',');
    const el = d.createElement('p');
    el.textContent = 'x';
    d.appendChild(el);
    o.docUse = [d.documentElement === el, el.ownerDocument === document].join(',');
    const f = new DocumentFragment();
    o.frag = [f instanceof DocumentFragment, f instanceof Node].join(',');
    const et = new EventTarget();
    let fired = 0;
    et.addEventListener('ping', () => { fired++; });
    const dispatched = et.dispatchEvent(new Event('ping'));
    o.et = [et instanceof EventTarget, fired, dispatched,
      Object.prototype.toString.call(et)].join(',');
    const illegal = [];
    for (const [name, C] of [['DOMTokenList', DOMTokenList],
      ['NamedNodeMap', NamedNodeMap], ['CSSStyleDeclaration', CSSStyleDeclaration],
      ['CSSStyleProperties', CSSStyleProperties], ['DOMStringMap', DOMStringMap],
      ['NodeList', NodeList], ['HTMLCollection', HTMLCollection]]) {
      let r;
      try { new C(); r = 'no-throw'; } catch (e) { r = e.name; }
      illegal.push(name + ':' + r);
    }
    o.illegal = illegal.join(' ');
    let plainDoc, plainText, plainEt;
    try { Document(); plainDoc = 'no-throw'; } catch (e) { plainDoc = e.name; }
    try { Text('x'); plainText = 'no-throw'; } catch (e) { plainText = e.name; }
    try { EventTarget(); plainEt = 'no-throw'; } catch (e) { plainEt = e.name; }
    o.plain = [plainDoc, plainText, plainEt].join(',');
    const ok = o.doc === 'true,false,true,true,9,0,[object Document]'
      && o.frag === 'true,true'
      && o.et === 'true,1,true,[object EventTarget]'
      && illegal.every(x => x.endsWith(':TypeError'))
      && o.plain === 'TypeError,TypeError,TypeError';
    return { ok, o };
  }));

  await runCheck('4 getComputedStyle live readonly CSSStyleProperties', async () => ev(() => {
    const o = {};
    const el = document.createElement('div');
    el.style.color = 'rgb(255, 0, 0)';
    document.body.appendChild(el);
    const cs = getComputedStyle(el);
    o.inst = [cs instanceof CSSStyleProperties, cs instanceof CSSStyleDeclaration,
      Object.prototype.toString.call(cs)].join(',');
    o.before = cs.color;
    el.style.color = 'rgb(0, 0, 255)';
    o.live = [cs.color, cs.getPropertyValue('color')].join('|');
    cs.setProperty('color', 'rgb(0, 255, 0)');
    try { cs.color = 'rgb(0, 255, 0)'; } catch (e) { /* strict hosts */ }
    o.readonly = [cs.color, el.style.color, cs.removeProperty('color')].join('|');
    o.surface = [cs.length > 0, cs.item(0) === cs[0], typeof cs[0],
      cs.parentRule === null,
      cs.getPropertyPriority('color') === '',
      cs.cssText.includes('color:')].join(',');
    o.elStyle = [el.style instanceof CSSStyleDeclaration,
      el.style instanceof CSSStyleProperties].join(',');
    const blue = o.live.split('|')[0];
    const ok = o.inst === 'true,true,[object CSSStyleProperties]'
      && ['rgb(255, 0, 0)', '#ff0000'].includes(o.before)
      && ['rgb(0, 0, 255)', '#0000ff'].includes(blue)
      && o.live === blue + '|' + blue
      && o.readonly.startsWith(blue + '|rgb(0, 0, 255)|')
      && o.surface === 'true,true,string,true,true,true'
      && o.elStyle === 'true,false';
    return { ok, o };
  }));

  await runCheck('5 classList DOMTokenList + attributes NamedNodeMap/Attr live', async () => ev(() => {
    const o = {};
    const el = document.createElement('div');
    el.className = 'a b';
    o.classList = [el.classList instanceof DOMTokenList,
      Object.prototype.toString.call(el.classList),
      el.classList.contains('a')].join(',');
    el.setAttribute('id', 'hero');
    el.setAttribute('title', 'T');
    const map = el.attributes;
    o.map = [map instanceof NamedNodeMap, el.attributes === map,
      Object.prototype.toString.call(map), map.length].join(',');
    const idAttr = map.getNamedItem('id');
    o.attr = [idAttr instanceof Attr, idAttr instanceof Node,
      idAttr instanceof EventTarget, idAttr.name, idAttr.value,
      idAttr.ownerElement === el, idAttr.nodeType, idAttr.nodeName,
      Object.prototype.toString.call(idAttr),
      map[0] === idAttr || map[1] === idAttr, map.id === idAttr,
      map.item(0) instanceof Attr, map.item(99) === null,
      map.getNamedItem('missing') === null].join(',');
    idAttr.value = 'hero2';
    o.attrSet = el.getAttribute('id');
    el.setAttribute('data-x', '1');
    o.live = [map.length, map.getNamedItem('data-x').value].join(',');
    const removed = map.removeNamedItem('title');
    o.removed = [removed.value, removed.ownerElement === null,
      el.hasAttribute('title'), map.length].join(',');
    let notFound;
    try { map.removeNamedItem('title'); notFound = 'no-throw'; }
    catch (e) { notFound = e.name; }
    o.notFound = notFound;
    const prev = map.setNamedItem(removed);
    o.reattach = [prev === null, el.getAttribute('title'),
      removed.ownerElement === el, map.getNamedItem('title') === removed].join(',');
    const other = document.createElement('span');
    let inUse;
    try { other.attributes.setNamedItem(removed); inUse = 'no-throw'; }
    catch (e) { inUse = e.name; }
    o.inUse = inUse;
    const ok = o.classList === 'true,[object DOMTokenList],true'
      && o.map === 'true,true,[object NamedNodeMap],3'
      && o.attr === 'true,true,true,id,hero,true,2,id,[object Attr],true,true,true,true,true'
      && o.attrSet === 'hero2' && o.live === '4,1'
      && o.removed === 'T,true,false,3' && o.notFound === 'NotFoundError'
      && o.reattach === 'true,T,true,true' && o.inUse === 'InUseAttributeError';
    return { ok, o };
  }));

  await runCheck('6 descriptors, constructor, global descriptor, tags', async () => ev(() => {
    const o = {};
    const desc = (obj, prop) => {
      const d = Object.getOwnPropertyDescriptor(obj, prop);
      return d ? [d.writable, d.enumerable, d.configurable].join('/') : 'absent';
    };
    o.protoDesc = [desc(Node, 'prototype'), desc(Text, 'prototype'),
      desc(HTMLInputElement, 'prototype'), desc(Event, 'prototype'),
      desc(IDBKeyRange, 'prototype'), desc(Document, 'prototype')].join(' ');
    o.ctorProp = [Node.prototype.constructor === Node,
      Text.prototype.constructor === Text,
      HTMLInputElement.prototype.constructor === HTMLInputElement,
      desc(Node.prototype, 'constructor')].join(',');
    o.globalDesc = [desc(window, 'Node'), desc(window, 'Text'),
      desc(window, 'IDBDatabase'), desc(window, 'HTMLInputElement')].join(' ');
    o.names = [Node.name, Text.name, IDBKeyRange.name, typeof IDBKeyRange].join(',');
    o.tags = [
      Object.prototype.toString.call(document.createElement('input')),
      Object.prototype.toString.call(document.createTextNode('x')),
      Object.prototype.toString.call(document.createComment('x')),
      Object.prototype.toString.call(document.createDocumentFragment()),
    ].join(' ');
    const ok = o.protoDesc ===
        'false/false/false false/false/false false/false/false false/false/false false/false/false false/false/false'
      && o.ctorProp === 'true,true,true,true/false/true'
      && o.globalDesc === 'true/false/true true/false/true true/false/true true/false/true'
      && o.names === 'Node,Text,IDBKeyRange,function'
      && o.tags === '[object HTMLInputElement] [object Text] [object Comment] [object DocumentFragment]';
    return { ok, o };
  }));

  await runCheck('7 brand checks + HTMLInputElement regression', async () => ev(() => {
    const o = {};
    const throws = fn => { try { fn(); return 'no-throw'; } catch (e) { return e.name; } };
    o.fakeEt = throws(() => EventTarget.prototype.addEventListener.call({}, 'x', () => {}));
    o.fakeNode = throws(() => Node.prototype.appendChild.call({}, document.createElement('i')));
    const el = document.createElement('div');
    document.body.appendChild(el);
    let fired = 0;
    EventTarget.prototype.addEventListener.call(el, 'brandping', () => { fired++; });
    el.dispatchEvent(new Event('brandping'));
    o.delegate = fired;
    const cs = getComputedStyle(el);
    o.fakeCs = throws(() => cs.getPropertyValue.call({}, 'color'));
    const attrGet = Object.getOwnPropertyDescriptor(Attr.prototype, 'value').get;
    o.fakeAttr = throws(() => attrGet.call({}));
    o.fakeRange = throws(() => IDBKeyRange.prototype.includes.call({}, 1));
    o.fakeToken = throws(() => DOMTokenList.prototype.contains
      ? DOMTokenList.prototype.contains.call({}, 'a') : (() => { throw new TypeError('absent'); })());
    const input = document.createElement('input');
    const ta = document.createElement('textarea');
    const sel = document.createElement('select');
    o.regression = [
      input instanceof HTMLInputElement, input instanceof HTMLElement,
      input instanceof Element, input instanceof Node, input instanceof EventTarget,
      ta instanceof HTMLTextAreaElement, sel instanceof HTMLSelectElement,
      input instanceof HTMLTextAreaElement,
    ].join(',');
    const ok = o.fakeEt === 'TypeError' && o.fakeNode === 'TypeError'
      && o.delegate === 1 && o.fakeCs === 'TypeError'
      && o.fakeAttr === 'TypeError' && o.fakeRange === 'TypeError'
      && o.regression === 'true,true,true,true,true,true,true,false';
    return { ok, o };
  }));

  await runCheck('8 IDB globals/instanceof + worker realm', async () => ev(async () => {
    const o = {};
    try { return await (async () => {
    const illegal = [];
    for (const [name, C] of [['IDBFactory', IDBFactory], ['IDBRequest', IDBRequest],
      ['IDBOpenDBRequest', IDBOpenDBRequest], ['IDBDatabase', IDBDatabase],
      ['IDBTransaction', IDBTransaction], ['IDBObjectStore', IDBObjectStore],
      ['IDBIndex', IDBIndex], ['IDBCursor', IDBCursor],
      ['IDBCursorWithValue', IDBCursorWithValue], ['IDBKeyRange', IDBKeyRange]]) {
      let r;
      try { new C(); r = 'no-throw'; } catch (e) { r = e.name; }
      illegal.push(name + ':' + r);
    }
    o.illegal = illegal.join(' ');
    o.stage = 'factory';
    o.factory = indexedDB instanceof IDBFactory;
    const range = IDBKeyRange.bound(1, 10, false, true);
    o.range = [range instanceof IDBKeyRange, range.includes(1), range.includes(10),
      range.includes(5), IDBKeyRange.only('a').includes('a'),
      Object.prototype.toString.call(range)].join(',');
    o.stage = 'vc';
    const vc = new IDBVersionChangeEvent('versionchange', { oldVersion: 1, newVersion: 2 });
    o.vcCtor = [vc instanceof IDBVersionChangeEvent, vc instanceof Event,
      vc.oldVersion, vc.newVersion, vc.type].join(',');
    o.stage = 'delete';
    await new Promise(resolve => {
      const del = indexedDB.deleteDatabase('m242-gate');
      del.onsuccess = del.onerror = del.onblocked = () => resolve();
      setTimeout(resolve, 3000);
    });
    o.stage = 'open';
    let upgradeEvent = null;
    const db = await new Promise((resolve, reject) => {
      const req = indexedDB.open('m242-gate', 1);
      o.openReq = [req instanceof IDBOpenDBRequest, req instanceof IDBRequest,
        req instanceof EventTarget].join(',');
      req.onupgradeneeded = e => {
        upgradeEvent = e;
        const store = req.result.createObjectStore('s', { keyPath: 'id' });
        store.createIndex('byV', 'v');
        store.put({ id: 1, v: 'a' });
        store.put({ id: 2, v: 'b' });
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(new Error('open failed'));
      setTimeout(() => reject(new Error('open timeout')), 5000);
    });
    o.stage = 'db';
    o.db = [db instanceof IDBDatabase, db instanceof EventTarget].join(',');
    o.upgrade = upgradeEvent ? [upgradeEvent instanceof IDBVersionChangeEvent,
      upgradeEvent instanceof Event, upgradeEvent.oldVersion,
      upgradeEvent.newVersion].join(',') : 'none';
    o.stage = 'tx';
    const tx = db.transaction('s', 'readonly');
    const store = tx.objectStore('s');
    const index = store.index('byV');
    o.txStoreIndex = [tx instanceof IDBTransaction, tx instanceof EventTarget,
      store instanceof IDBObjectStore, index instanceof IDBIndex].join(',');
    const getReq = store.get(1);
    o.getReq = [getReq instanceof IDBRequest, getReq instanceof IDBOpenDBRequest].join(',');
    await new Promise(resolve => {
      getReq.onsuccess = getReq.onerror = () => resolve();
      setTimeout(resolve, 3000);
    });
    o.stage = 'cursor';
    const cursor = await new Promise(resolve => {
      const req = store.openCursor();
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
      setTimeout(() => resolve(null), 3000);
    });
    o.cursor = cursor ? [cursor instanceof IDBCursorWithValue,
      cursor instanceof IDBCursor, cursor.value && cursor.value.v].join(',') : 'none';
    o.stage = 'keyCursor';
    const keyCursor = await new Promise(resolve => {
      const req = store.openKeyCursor();
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
      setTimeout(() => resolve(null), 3000);
    });
    o.keyCursor = keyCursor ? [keyCursor instanceof IDBCursor,
      keyCursor instanceof IDBCursorWithValue].join(',') : 'none';
    db.close();
    o.stage = 'worker';
    o.worker = await new Promise(resolve => {
      let w;
      try { w = new Worker('/w242.js'); } catch (e) { resolve('ctor:' + e.name); return; }
      const timer = setTimeout(() => resolve('timeout'), 5000);
      w.onmessage = e => { clearTimeout(timer); w.terminate(); resolve(e.data); };
      w.onerror = () => { clearTimeout(timer); resolve('worker-error'); };
      w.postMessage('go');
    });
    const ok = illegal.every(x => x.endsWith(':TypeError'))
      && o.factory === true
      && o.range === 'true,true,false,true,true,[object IDBKeyRange]'
      && o.vcCtor === 'true,true,1,2,versionchange'
      && o.openReq === 'true,true,true'
      && o.db === 'true,true'
      && o.upgrade === 'true,true,0,1'
      && o.txStoreIndex === 'true,true,true,true'
      && o.getReq === 'true,false'
      && o.cursor === 'true,true,a'
      && o.keyCursor === 'true,false'
      && o.worker === 'et:function,true,true,true,node:undefined,event:true';
    return { ok, o };
    })(); } catch (e) { o.error = e.name + ': ' + e.message; return { ok: false, o }; }
  }));
} catch (e) { console.error('[m242] FATAL ' + String(e?.stack ?? e)); code = 1; }
finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: code === 0 && passed === results.length && results.length === 8, passed, failed: results.length - passed }));
  try { await browser?.close(); } catch {}
  proc.kill('SIGKILL'); srv.close();
  process.exit(code === 0 && passed === 8 ? 0 : 1);
}
