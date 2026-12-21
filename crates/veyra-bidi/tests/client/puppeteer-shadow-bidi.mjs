// Gate (M180, BiDi): shadow DOM Tier 1. Twin of
// playwright-shadow.mjs (same fixture, same checks; transport
// tail: PQuery piercing + locateNodes shadowRoot property).
// Continue-on-failure recorder (M179 §7 A1).
// Nondiscriminating: nd1 title + nd2 createElement typeof.
//
// Usage: node puppeteer-shadow-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>Shadow Page</title></head><body>' +
  '<div id="host"><p slot="title">Title Text</p><p>Light Text</p></div>' +
  '<div id="closed-host"></div>' +
  '<div id="dsd"><template shadowrootmode="open">' +
  '<span id="dsd-in">dsd-body</span></template></div>' +
  '<script>' +
  'window.__root = document.getElementById("host").attachShadow({mode:"open"});' +
  'window.__root.innerHTML = "<button id=sbtn>shadow-text</button>" +' +
  '  "<slot name=title></slot><slot>fb</slot>";' +
  'window.__closedRoot = document.getElementById("closed-host")' +
  '  .attachShadow({mode:"closed"});' +
  'window.__closedRoot.innerHTML = "<button id=cbtn>closed-text</button>" +' +
  '  "<slot>closed-fallback</slot>";' +
  '</script></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;

const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const wsUrl = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`no ws url in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); }
    else setTimeout(poll, 50);
  };
  poll();
});

let passed = 0;
const failures = [];
const check = async (step, fn, expected) => {
  try {
    const got = await fn();
    if (got !== expected) {
      failures.push(step);
      console.error(`[puppeteer-shadow-bidi] FAIL ${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      return;
    }
    passed += 1;
    console.error(`[puppeteer-shadow-bidi] ${step} OK`);
  } catch (e) {
    failures.push(step);
    console.error(`[puppeteer-shadow-bidi] FAIL ${step}: ${e.message}`);
  }
};

let code = 0;
try {
  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    await check('nd1 main title', async () => page.title(), 'Shadow Page');
    await check('nd2 createElement typeof',
      () => page.evaluate(() => typeof document.createElement), 'function');

    await check('1 attach open identity/host/mode',
      () => page.evaluate(() => {
        const h = document.getElementById('host');
        const r = window.__root;
        return [h.shadowRoot === r, r.host === h, r.mode, r.nodeType,
          r instanceof ShadowRoot, r instanceof DocumentFragment].join('|');
      }), 'true|true|open|11|true|true');
    await check('2 closed shadowRoot null, root returned',
      () => page.evaluate(() => {
        const h = document.getElementById('closed-host');
        return [String(h.shadowRoot), window.__closedRoot.mode,
          window.__closedRoot.host === h].join('|');
      }), 'null|closed|true');
    await check('3 encapsulation both ways',
      () => page.evaluate(() => {
        const r = window.__root;
        return [
          r.querySelector('#sbtn').textContent,
          String(document.querySelector('#sbtn')),
          String(document.getElementById('host').querySelector('#sbtn')),
          r.getElementById('sbtn').textContent,
          document.getElementById('host').textContent.includes('shadow-text'),
        ].join('|');
      }), 'shadow-text|null|null|shadow-text|false');
    await check('4 getRootNode composed',
      () => page.evaluate(() => {
        const b = window.__root.querySelector('#sbtn');
        return [b.getRootNode() === window.__root,
          b.getRootNode({ composed: true }) === document,
          b.isConnected,
          document.getElementById('host').contains(b)].join('|');
      }), 'true|true|true|true');
    await check('5 retargeting composed',
      () => page.evaluate(() => {
        const h = document.getElementById('host');
        const b = window.__root.querySelector('#sbtn');
        const seen = [];
        b.addEventListener('ping', (e) => seen.push('in:' + e.target.id));
        h.addEventListener('ping', (e) => seen.push('host:' + (e.target === h)));
        document.addEventListener('ping', (e) => seen.push('doc:' + (e.target === h)));
        b.dispatchEvent(new CustomEvent('ping', { bubbles: true, composed: true }));
        return seen.join(';');
      }), 'in:sbtn;host:true;doc:true');
    await check('6 non-composed stops at root',
      () => page.evaluate(() => {
        const h = document.getElementById('host');
        const b = window.__root.querySelector('#sbtn');
        const seen = [];
        b.addEventListener('pong', () => seen.push('in'));
        h.addEventListener('pong', () => seen.push('host'));
        b.dispatchEvent(new CustomEvent('pong', { bubbles: true, composed: false }));
        return seen.join(';');
      }), 'in');
    await check('7 composedPath open full, closed hidden',
      () => page.evaluate(() => {
        const b = window.__root.querySelector('#sbtn');
        let openPath = '';
        document.addEventListener('path1', (e) => {
          openPath = e.composedPath().map((n) => n.id || n.nodeName).join(',');
        });
        b.dispatchEvent(new CustomEvent('path1', { bubbles: true, composed: true }));
        const cb = window.__closedRoot.querySelector('#cbtn');
        let closedPath = '';
        document.addEventListener('path2', (e) => {
          closedPath = e.composedPath().map((n) => n.id || n.nodeName).join(',');
        });
        cb.dispatchEvent(new CustomEvent('path2', { bubbles: true, composed: true }));
        return openPath + '||' + closedPath;
      }),
      'sbtn,#document-fragment,host,BODY,HTML,#document,||closed-host,BODY,HTML,#document,');
    await check('8 slot assignment + fallback',
      () => page.evaluate(() => {
        const r = window.__root;
        const slots = r.querySelectorAll('slot');
        const h = document.getElementById('host');
        return [
          slots[0].assignedNodes().map((n) => n.textContent).join(','),
          slots[1].assignedElements().map((n) => n.textContent).join(','),
          h.children[0].assignedSlot === slots[0],
          window.__closedRoot.querySelector('slot')
            .assignedNodes({ flatten: true })[0].textContent,
        ].join('|');
      }), 'Title Text|Light Text|true|closed-fallback');
    await check('9 attach errors',
      () => page.evaluate(() => {
        const h = document.getElementById('host');
        let dbl = '', bad = '', badHost = '';
        try { h.attachShadow({ mode: 'open' }); } catch (e) { dbl = e.name; }
        try { document.createElement('div').attachShadow({ mode: 'x' }); }
        catch (e) { bad = e.name; }
        try { document.createElement('input').attachShadow({ mode: 'open' }); }
        catch (e) { badHost = e.name; }
        return [dbl, bad, badHost].join('|');
      }), 'NotSupportedError|TypeError|NotSupportedError');
    await check('10 declarative shadow DOM',
      () => page.evaluate(() => {
        const d = document.getElementById('dsd');
        return [d.shadowRoot !== null,
          d.shadowRoot.querySelector('#dsd-in').textContent,
          String(d.querySelector('template'))].join('|');
      }), 'true|dsd-body|null');

    await check('11 selector piercing open root',
      async () => {
        const handle = await page.$('::-p-text(shadow-text)');
        return handle !== null;
      }, true);
    await check('12 piercing click retargets to host',
      async () => {
        await page.evaluate(() => {
          window.__clickTarget = '';
          document.getElementById('host').addEventListener('click', (e) => {
            window.__clickTarget = e.target.id;
          });
        });
        const handle = await page.$('#host >>> #sbtn');
        if (!handle) return 'no-handle';
        // Same Tier 1 adjudication as the CDP twin: no shadow
        // layout box, so a real input click cannot land;
        // dispatch through the pierced handle instead.
        await handle.evaluate((el) => el.click());
        return page.evaluate(() => window.__clickTarget);
      }, 'host');
    await check('13 shadow root ParentNode surface',
      async () => {
        // The locateNodes wire shape (shadowRoot property) is
        // pinned by the Rust bidi_locate_nodes test; here the
        // JS-visible ParentNode surface of the root.
        return page.evaluate(() => {
          const h = document.getElementById('host');
          return h.shadowRoot.mode + '|' + h.shadowRoot.childElementCount;
        });
      }, 'open|3');

    console.log(JSON.stringify({ ok: failures.length === 0, passed, failures }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-shadow-bidi] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
