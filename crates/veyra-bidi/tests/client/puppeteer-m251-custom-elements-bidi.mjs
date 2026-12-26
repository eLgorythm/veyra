// Gate M251 (Puppeteer BiDi): autonomous custom elements Tier 1.
// Twin: playwright-m251-custom-elements.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><style>
  x-parsed { color: rgb(1, 2, 3); }
  x-parsed:defined { color: rgb(9, 8, 7); }
</style><body><x-parsed data-v="1"></x-parsed><p>hi</p></body>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m251] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 define + createElement + registry', async () => ev(() => {
    const o = {};
    window.__log = [];
    class XFoo extends HTMLElement {
      constructor() { super(); this.made = 41; window.__log.push('ctor'); }
      connectedCallback() { window.__log.push('connected'); }
    }
    window.__XFoo = XFoo;
    o.before = customElements.get('x-foo');
    customElements.define('x-foo', XFoo);
    o.get = customElements.get('x-foo') === XFoo;
    o.getName = customElements.getName(XFoo);
    o.getNameNull = customElements.getName(class extends HTMLElement {});
    const el = document.createElement('x-foo');
    o.instance = [el instanceof XFoo, el instanceof HTMLElement, el instanceof Element,
      el.made, el.tagName, el.constructor === XFoo].join(',');
    o.logAfterCreate = window.__log.join(',');
    document.body.appendChild(el);
    o.logAfterAppend = window.__log.join(',');
    o.registry = [customElements instanceof CustomElementRegistry,
      typeof customElements.define, typeof customElements.whenDefined].join(',');
    const ok = o.before === undefined && o.get === true && o.getName === 'x-foo'
      && o.getNameNull === null && o.instance === 'true,true,true,41,X-FOO,true'
      && o.logAfterCreate === 'ctor' && o.logAfterAppend === 'ctor,connected'
      && o.registry === 'true,function,function';
    return { ok, o };
  }));

  await runCheck('2 parser upgrade + :defined', async () => ev(() => {
    const o = {};
    const el = document.querySelector('x-parsed');
    o.beforeProto = el instanceof HTMLUnknownElement;
    o.beforeDefined = el.matches(':defined');
    const log = [];
    class XParsed extends HTMLElement {
      static observedAttributes = ['data-v'];
      constructor() { super(); log.push('ctor'); }
      attributeChangedCallback(n, oldV, newV) { log.push(`attr:${n}:${oldV}->${newV}`); }
      connectedCallback() { log.push('connected'); }
    }
    customElements.define('x-parsed', XParsed);
    o.log = log.join(',');
    o.instance = el instanceof XParsed;
    o.afterDefined = el.matches(':defined');
    o.divDefined = document.createElement('div').matches(':defined');
    o.color = getComputedStyle(el).color;
    const ok = o.beforeProto === true && o.beforeDefined === false
      && o.log === 'ctor,attr:data-v:null->1,connected' && o.instance === true
      && o.afterDefined === true && o.divDefined === true
      && (o.color === 'rgb(9, 8, 7)' || o.color === '#090807');
    return { ok, o };
  }));

  await runCheck('3 lifecycle order move/subtree/remove', async () => ev(() => {
    const log = [];
    class XLife extends HTMLElement {
      connectedCallback() { log.push('c:' + this.id); }
      disconnectedCallback() { log.push('d:' + this.id); }
    }
    customElements.define('x-life', XLife);
    const host = document.createElement('div');
    const a = document.createElement('x-life'); a.id = 'a';
    const b = document.createElement('x-life'); b.id = 'b';
    a.appendChild(b);
    document.body.appendChild(host);
    host.appendChild(a);
    const afterAppend = log.join(',');
    const host2 = document.createElement('div');
    document.body.appendChild(host2);
    host2.appendChild(a); // move: disconnect then connect, tree order
    const afterMove = log.join(',');
    a.remove();
    const afterRemove = log.join(',');
    const ok = afterAppend === 'c:a,c:b'
      && afterMove === 'c:a,c:b,d:a,d:b,c:a,c:b'
      && afterRemove === 'c:a,c:b,d:a,d:b,c:a,c:b,d:a,d:b';
    return { ok, afterAppend, afterMove, afterRemove };
  }));

  await runCheck('4 attributeChanged observed only', async () => ev(() => {
    const log = [];
    class XAttr extends HTMLElement {
      static get observedAttributes() { return ['data-x']; }
      attributeChangedCallback(n, oldV, newV) { log.push(`${n}:${oldV}->${newV}`); }
    }
    customElements.define('x-attr', XAttr);
    const el = document.createElement('x-attr');
    el.setAttribute('data-x', '1');
    el.setAttribute('data-y', '9');
    el.setAttribute('data-x', '2');
    el.removeAttribute('data-x');
    el.dataset.x = '3';
    const got = log.join(',');
    return { ok: got === 'data-x:null->1,data-x:1->2,data-x:2->null,data-x:null->3', got };
  }));

  await runCheck('5 whenDefined', async () => ev(async () => {
    const o = {};
    const p = customElements.whenDefined('x-later');
    class XLater extends HTMLElement {}
    customElements.define('x-later', XLater);
    o.resolved = (await p) === XLater;
    o.already = (await customElements.whenDefined('x-later')) === XLater;
    o.invalid = await customElements.whenDefined('NoHyphen')
      .then(() => 'resolved', e => e.name);
    const ok = o.resolved && o.already && o.invalid === 'SyntaxError';
    return { ok, o };
  }));

  await runCheck('6 validation errors honest', async () => ev(() => {
    const o = {};
    const grab = fn => { try { fn(); return 'no-throw'; } catch (e) { return e.name; } };
    o.badName = grab(() => customElements.define('nohyphen', class extends HTMLElement {}));
    o.upperName = grab(() => customElements.define('X-Upper', class extends HTMLElement {}));
    o.reserved = grab(() => customElements.define('font-face', class extends HTMLElement {}));
    o.duplicate = grab(() => customElements.define('x-foo', class extends HTMLElement {}));
    o.duplicateCtor = grab(() => customElements.define('x-foo2', window.__XFoo));
    o.notElement = grab(() => customElements.define('x-bad', class {}));
    o.extendsDiv = grab(() => customElements.define('x-bad2', class extends HTMLDivElement {}));
    o.builtin = grab(() => customElements.define('x-bad3',
      class extends HTMLButtonElement {}, { extends: 'button' }));
    o.formAssoc = grab(() => customElements.define('x-bad4',
      class extends HTMLElement { static formAssociated = true; }));
    o.newHtml = grab(() => new HTMLElement());
    o.internals = typeof document.createElement('x-foo').attachInternals;
    o.elementInternals = typeof window.ElementInternals;
    const ok = o.badName === 'SyntaxError' && o.upperName === 'SyntaxError'
      && o.reserved === 'SyntaxError' && o.duplicate === 'NotSupportedError'
      && o.duplicateCtor === 'NotSupportedError' && o.notElement === 'TypeError'
      && o.extendsDiv === 'TypeError' && o.builtin === 'NotSupportedError'
      && o.formAssoc === 'NotSupportedError' && o.newHtml === 'TypeError'
      && o.internals === 'undefined' && o.elementInternals === 'undefined';
    return { ok, o };
  }));

  await runCheck('7 upgrade() + innerHTML + adopted', async () => ev(() => {
    const o = {};
    const log = [];
    class XUp extends HTMLElement {
      constructor() { super(); log.push('ctor'); }
      connectedCallback() { log.push('connected'); }
      adoptedCallback() { log.push('adopted'); }
      disconnectedCallback() { log.push('disconnected'); }
    }
    // Detached tree built before define, upgraded manually.
    const host = document.createElement('div');
    host.innerHTML = '<x-up id="u1"></x-up>';
    customElements.define('x-up', XUp);
    o.afterDefine = log.join(',');
    customElements.upgrade(host);
    o.afterUpgrade = log.join(',');
    document.body.appendChild(host);
    o.afterAppend = log.join(',');
    // innerHTML insertion after define upgrades + connects.
    const host2 = document.createElement('div');
    document.body.appendChild(host2);
    host2.innerHTML = '<x-up id="u2"></x-up>';
    o.afterInner = log.join(',');
    const u1 = host.querySelector('x-up');
    document.adoptNode(u1);
    o.afterAdopt = log.join(',');
    const ok = o.afterDefine === '' && o.afterUpgrade === 'ctor'
      && o.afterAppend === 'ctor,connected'
      && o.afterInner === 'ctor,connected,ctor,connected'
      && o.afterAdopt === 'ctor,connected,ctor,connected,disconnected,adopted';
    return { ok, o };
  }));

  await runCheck('8 subclass + old surface', async () => ev(() => {
    const o = {};
    class XSub extends window.__XFoo {}
    customElements.define('x-sub', XSub);
    const el = document.createElement('x-sub');
    o.sub = [el instanceof XSub, el instanceof window.__XFoo, el.made].join(',');
    o.title = document.title;
    o.div = document.createElement('div') instanceof HTMLDivElement;
    o.shadow = (() => {
      const host = document.createElement('x-sub');
      const root = host.attachShadow({ mode: 'open' });
      return root === host.shadowRoot;
    })();
    const ok = o.sub === 'true,true,41' && o.title === 'Gate'
      && o.div === true && o.shadow === true;
    return { ok, o };
  }));

  // Per-realm isolation: a second page has an empty registry.
  try {
  const page2 = await browser.newPage();
  await page2.goto(origin + '/'); await sleep(300);
  const isolated = await page2.evaluate(() =>
    typeof customElements + ',' + String(customElements.get('x-foo')));
  record('8b realm isolation', isolated === 'object,undefined', isolated);
  } catch (e) { record('8b realm isolation', false, String(e?.message ?? e)); }
} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m251] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 9 ? 0 : 1);
