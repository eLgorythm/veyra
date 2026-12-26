// Gate M248 (Puppeteer BiDi): audit small-fix batch.
// Twin: puppeteer-m248-audit-fixes-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body><p id="host">HelloGateWorld</p></body>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m248] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 select.remove + relList', async () => ev(() => {
    const o = {};
    const s = document.createElement('select');
    s.add(new Option('A', 'a')); s.add(new Option('B', 'b'));
    s.selectedIndex = 1;
    s.remove(0);
    o.after = [s.length, s.value, s.options[0].value].join(',');
    s.remove(); s.remove(9); s.remove(-1);
    o.noop = s.length;
    const a = document.createElement('a');
    a.rel = 'noopener';
    o.anchor = [a.relList instanceof DOMTokenList, a.relList.contains('noopener'),
      a.relList.supports('noopener'), a.relList.supports('bogus-token-248')].join(',');
    a.relList.add('noreferrer'); o.anchorRel = a.rel;
    const l = document.createElement('link'); l.rel = 'stylesheet';
    o.link = [l.relList.contains('stylesheet'), l.relList.supports('stylesheet')].join(',');
    const ar = document.createElement('area'); ar.rel = 'noopener';
    o.area = [ar instanceof HTMLAreaElement, ar.relList.contains('noopener')].join(',');
    const ok = o.after === '1,b,b' && o.noop === 1
      && o.anchor === 'true,true,true,false'
      && o.anchorRel.includes('noreferrer')
      && o.link === 'true,true' && o.area === 'true,true';
    return { ok, o };
  }));

  await runCheck('2 legacy init family', async () => ev(() => {
    const o = {};
    const e = document.createEvent('Event');
    e.initEvent('x248', true, true);
    o.event = [e.type, e.bubbles, e.cancelable].join(',');
    const m = document.createEvent('MouseEvents');
    m.initMouseEvent('click', true, true, window, 2, 10, 11, 12, 13,
      true, false, true, false, 1, document.body);
    o.mouse = [m.type, m.view === window, m.detail, m.screenX, m.clientY,
      m.ctrlKey, m.altKey, m.shiftKey, m.button,
      m.relatedTarget === document.body].join(',');
    const u = document.createEvent('UIEvents');
    u.initUIEvent('resize', false, false, window, 3);
    o.ui = [u.type, u.view === window, u.detail].join(',');
    const c = document.createEvent('CustomEvent');
    c.initCustomEvent('y248', true, false, { n: 7 });
    o.custom = [c.type, c.detail.n].join(',');
    const k = document.createEvent('KeyboardEvent');
    k.initKeyboardEvent('keydown', true, true, window, 'Enter', 0, 'Control Shift', true);
    o.kbd = [k.key, k.ctrlKey, k.shiftKey, k.altKey, k.repeat].join(',');
    const ok = o.event === 'x248,true,true'
      && o.mouse === 'click,true,2,10,13,true,false,true,1,true'
      && o.ui === 'resize,true,3' && o.custom === 'y248,7'
      && o.kbd === 'Enter,true,true,false,true';
    return { ok, o };
  }));

  await runCheck('3 outerText setter + view retention', async () => ev(() => {
    const o = {};
    const host = document.createElement('div');
    const d = document.createElement('div');
    d.innerHTML = 'a<br>b'; host.appendChild(d);
    document.body.appendChild(host);
    o.get = d.outerText.includes('a') && d.outerText.includes('b');
    d.outerText = 'x\ny';
    o.parent = host.innerHTML;
    o.detached = d.parentNode === null;
    host.remove();
    o.mouseView = new MouseEvent('click', { view: window }).view === window;
    o.kbdView = new KeyboardEvent('keydown', { view: window }).view === window;
    o.ptrView = new PointerEvent('pointerdown', { view: window }).view === window;
    o.uiView = new UIEvent('x', { view: window, detail: 5 }).detail;
    o.nullView = String(new MouseEvent('click').view);
    const ok = o.get === true && o.parent === 'x<br>y' && o.detached === true
      && o.mouseView && o.kbdView && o.ptrView && o.uiView === 5
      && o.nullView === 'null';
    return { ok, o };
  }));

  await runCheck('4 charset/CDATA/PI/caretPosition', async () => ev(() => {
    const o = {};
    o.charset = [document.charset, document.characterSet].join(',');
    try { document.createCDATASection('x'); o.cdataHtml = 'no-throw'; }
    catch (e) { o.cdataHtml = e.name; }
    const xml = new DOMParser().parseFromString('<r/>', 'text/xml');
    const cd = xml.createCDATASection('a<b');
    o.cdata = [cd.nodeType, cd.data, cd instanceof CDATASection, cd instanceof Text].join(',');
    const pi = document.createProcessingInstruction('xml-stylesheet', 'href="x"');
    o.pi = [pi.nodeType, pi.target, pi.data,
      pi instanceof ProcessingInstruction].join(',');
    try { document.createProcessingInstruction('bad target', 'x'); o.piBad = 'no-throw'; }
    catch (e) { o.piBad = e.name; }
    const el = document.getElementById('host');
    const r = el.getBoundingClientRect();
    const cp = document.caretPositionFromPoint(r.left + 2, r.top + 2);
    o.caret = cp === null ? 'null' : [cp instanceof CaretPosition,
      !!cp.offsetNode, cp.offset, typeof cp.getClientRect].join(',');
    const ok = o.charset === 'UTF-8,UTF-8' && o.cdataHtml === 'NotSupportedError'
      && o.cdata === '4,a<b,true,true'
      && o.pi === '7,xml-stylesheet,href="x",true'
      && o.piBad === 'InvalidCharacterError'
      && o.caret === 'true,true,0,function';
    return { ok, o };
  }));

  await runCheck('5 Storage/TreeWalker ctors', async () => ev(() => {
    const o = {};
    o.storage = [typeof Storage, localStorage instanceof Storage,
      sessionStorage instanceof Storage,
      Object.getPrototypeOf(localStorage) === Object.getPrototypeOf(sessionStorage)].join(',');
    try { new Storage(); o.storageNew = 'no-throw'; } catch (e) { o.storageNew = e.name; }
    localStorage.setItem('m248', 'v');
    o.roundtrip = localStorage.getItem('m248');
    localStorage.removeItem('m248');
    const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT);
    o.walker = [typeof TreeWalker, tw instanceof TreeWalker,
      tw.nextNode() !== null].join(',');
    try { new TreeWalker(); o.walkerNew = 'no-throw'; } catch (e) { o.walkerNew = e.name; }
    const ok = o.storage.startsWith('function,true,true')
      && o.storageNew === 'TypeError' && o.roundtrip === 'v'
      && o.walker === 'function,true,true' && o.walkerNew === 'TypeError';
    return { ok, o };
  }));

  await runCheck('6 on* handlers remainder', async () => ev(() => {
    const o = {};
    const names = ['onsearch', 'onorientationchange', 'onopen', 'onloadend',
      'onpointerrawupdate', 'oncompositionstart', 'oncompositionupdate',
      'oncompositionend'];
    o.inDoc = names.map(n => n in document).join(',');
    o.inEl = names.map(n => n in document.body).join(',');
    o.inWin = names.map(n => n in window).join(',');
    let fired = 0;
    document.body.onsearch = () => { fired++; };
    document.body.dispatchEvent(new Event('search'));
    o.fired = fired;
    o.getter = typeof document.body.onsearch;
    document.body.onsearch = null;
    o.cleared = String(document.body.onsearch);
    const ok = !o.inDoc.includes('false') && !o.inEl.includes('false')
      && !o.inWin.includes('false') && o.fired === 1
      && o.getter === 'function' && o.cleared === 'null';
    return { ok, o };
  }));

  await runCheck('7 scrollTo after dynamic spacer', async () => ev(() => {
    const o = {};
    const sp = document.createElement('div');
    sp.style.height = '3000px';
    document.body.appendChild(sp);
    window.scrollTo(0, 500);
    o.y = window.scrollY;
    window.scrollBy(0, 100);
    o.y2 = window.scrollY;
    sp.remove();
    window.scrollTo(0, 0);
    o.reset = window.scrollY;
    const ok = o.y === 500 && o.y2 === 600 && o.reset === 0;
    return { ok, o };
  }));

  await runCheck('8 old surface intact', async () => ev(() => {
    const o = {};
    const el = document.getElementById('host');
    o.chain = [el instanceof Element, document instanceof HTMLDocument,
      getComputedStyle(el) instanceof CSSStyleDeclaration,
      new DOMParser().parseFromString('<x/>', 'text/xml').documentElement.tagName,
      document.createEvent('MouseEvents') instanceof MouseEvent].join(',');
    o.known = [typeof fetch, typeof customElements].join(',');
    const ok = o.chain === 'true,true,true,x,true'
      && o.known === 'function,undefined';
    return { ok, o };
  }));
} catch (e) { console.error('[m248] FATAL ' + String(e?.stack ?? e)); code = 1; }
finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: code === 0 && passed === results.length && results.length === 8, passed, failed: results.length - passed }));
  try { await browser?.close(); } catch {}
  proc.kill('SIGKILL'); srv.close();
  process.exit(code === 0 && passed === 8 ? 0 : 1);
}
