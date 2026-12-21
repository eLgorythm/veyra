// JS-compat diagnostics (testing #3): bisect the BiDi failures before
// fixing fixtures/expectations. Each probe is independent; a THROWS
// result is data. Exit 0 = probe completed.
// Usage: node jscompat-diag.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end('<!doctype html><html><head><title>Diag</title></head><body><ul id="list"><li>one</li><li>two</li></ul><div id="a">alpha</div></body></html>');
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const pageErrors = [];
try {
  const bidiWs = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no ws URL in 10s: ${serverErr}`)), 10_000);
    const onData = () => {
      const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/)
        || serverOut.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) { clearTimeout(timer); resolve(m[1]); }
    };
    server.stdout.on('data', onData);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    onData();
  });
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  page.on('pageerror', (e) => pageErrors.push(String(e?.message ?? e)));
  await page.goto(fixtureUrl, { timeout: 30_000 });

  const probe = async (name, fnSrc) => {
    try {
      const v = await page.evaluate(fnSrc);
      console.log(JSON.stringify({ [name]: v }));
    } catch (e) {
      console.log(JSON.stringify({ [name]: `EVAL-THROWS:${e?.name ?? ''}:${e?.message ?? e}` }));
    }
  };
  // --- DOM bisect: which step throws? ---
  await probe('children_typeof', () => typeof document.getElementById('list').children);
  await probe('children_length', () => document.getElementById('list').children.length);
  await probe('firstElementChild', () => typeof document.getElementById('list').firstElementChild);
  await probe('childNodes_length', () => document.getElementById('list').childNodes.length);
  await probe('firstChild', () => typeof document.getElementById('list').firstChild);
  await probe('qsa_length', () => document.querySelectorAll('li').length);
  await probe('qsa_array_from', () => Array.from(document.querySelectorAll('li')).map((li) => li.textContent).join(','));
  await probe('qsa_index', () => document.querySelectorAll('li')[0].textContent);
  await probe('createElement_append', () => {
    const el = document.createElement('div');
    el.textContent = 'made';
    document.body.appendChild(el);
    return document.getElementById('list') ? 'ok' : 'no-list';
  });
  await probe('removeChild_qs', () => {
    const list = document.getElementById('list');
    const before = list.querySelectorAll('li').length;
    list.removeChild(list.querySelector('li'));
    return before + '->' + list.querySelectorAll('li').length;
  });
  // --- window.onerror: is the handler invoked for a script error? ---
  await probe('onerror_invoked', () => {
    window.__errs2 = [];
    window.onerror = function (m) { window.__errs2.push(String(m)); return true; };
    const s = document.createElement('script');
    s.textContent = "throw new Error('boom-diag');";
    document.body.appendChild(s);
    return 'handler-set';
  });
  await sleep(500);
  await probe('onerror_recorded', () => window.__errs2.join('|') || '<empty>');
  console.log(JSON.stringify({ pageErrors }));
  // --- URL.href fragment ---
  await probe('url_href_frag', () => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href);
  await probe('url_hash', () => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').hash);
  await probe('url_href_nofrag', () => new URL('https://example.com/p').href);
  // --- history.pushState + location.pathname ---
  await probe('pushState_pathname', () => {
    history.pushState({}, '', '/pushed-diag');
    return location.pathname + '|' + location.href;
  });
  await probe('page_url_after_pushState', () => 'see-node-side');
  console.log(JSON.stringify({ pageUrl: page.url() }));
  await probe('popstate_on_back', async () => {
    const seen = await new Promise((resolve) => {
      window.addEventListener('popstate', () => resolve('popstate:' + location.pathname), { once: true });
      history.back();
      setTimeout(() => resolve('no-popstate:' + location.pathname), 1000);
    });
    return seen;
  });
  console.log(JSON.stringify({ pageUrlAfterBack: page.url() }));
  // --- location.href setter ---
  await probe('location_href_desc', () => {
    const d = Object.getOwnPropertyDescriptor(location, 'href')
      || Object.getOwnPropertyDescriptor(Object.getPrototypeOf(location), 'href');
    return d ? `get:${typeof d.get},set:${typeof d.set}` : 'no-desc';
  });
  await probe('location_href_assign', () => {
    try { location.href = fixtureUrl + '#hash-target'; return 'assigned'; }
    catch (e) { return 'THROWS:' + e.name; }
  });
  await sleep(800);
  console.log(JSON.stringify({ pageUrlAfterHrefAssign: page.url() }));
  await browser.close();
} catch (error) {
  console.error(`[jscompat-diag] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
