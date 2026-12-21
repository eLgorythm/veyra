// JS-compat audit probe (testing #3, §2): settle open scope questions
// from SOURCE + RUNTIME before writing fixtures. Spawns `veyra bidi`
// (debug), connects Puppeteer, evaluates typeof/constructor probes on a
// local fixture. Exit 0 = probe completed (results on stdout as JSON;
// a "missing" result is data, not failure).
// Usage: node jscompat-probe.mjs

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
  res.end('<!doctype html><html><head><title>Probe</title></head><body><div id="t">probe</div></body></html>');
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
  await page.goto(fixtureUrl, { timeout: 30_000 });
  const r = await page.evaluate(async () => {
    const out = {};
    const t = (name, fn) => {
      try { out[name] = fn(); } catch (e) { out[name] = `THROWS:${e?.name ?? e}`; }
    };
    t('queueMicrotask', () => typeof queueMicrotask);
    t('structuredClone', () => typeof structuredClone);
    t('self', () => typeof self);
    t('window_is_globalThis', () => window === globalThis);
    t('KeyboardEvent_ctor', () => typeof KeyboardEvent);
    t('KeyboardEvent_new', () => { const e = new KeyboardEvent('keydown', { key: 'a' }); return e.key; });
    t('MouseEvent_new', () => { const e = new MouseEvent('click', { bubbles: true }); return e.bubbles; });
    t('InputEvent_ctor', () => typeof InputEvent);
    t('Event_ctor', () => typeof Event);
    t('CustomEvent_new', () => { const e = new CustomEvent('x', { detail: 42 }); return e.detail; });
    t('classList', () => typeof document.body.classList);
    t('outerHTML', () => typeof document.documentElement.outerHTML);
    t('XMLSerializer', () => typeof XMLSerializer);
    t('navigator_userAgent', () => typeof navigator.userAgent);
    t('navigator_platform', () => typeof navigator.platform);
    t('navigator_maxTouchPoints', () => navigator.maxTouchPoints);
    t('document_title_set', () => { document.title = 'Probe2'; return document.title; });
    t('fetch', () => typeof fetch);
    t('WebSocket', () => typeof WebSocket);
    t('XMLHttpRequest', () => typeof XMLHttpRequest);
    t('localStorage', () => typeof localStorage);
    t('sessionStorage', () => typeof sessionStorage);
    t('MutationObserver', () => typeof MutationObserver);
    t('URL', () => typeof URL);
    t('URLSearchParams', () => typeof URLSearchParams);
    t('history_pushState', () => typeof history.pushState);
    t('location_assign', () => typeof location.assign);
    t('rAF', () => typeof requestAnimationFrame);
    t('performance_now', () => typeof performance.now);
    t('strict_undeclared', () => {
      const f = new Function("'use strict'; try { __undeclared_xyz = 1; return 'no-throw'; } catch (e) { return 'throws:' + e.name; }");
      return f();
    });
    t('class_extends', () => {
      class A { m() { return 1; } }
      class B extends A { m() { return super.m() + 1; } }
      return new B().m();
    });
    t('optional_chaining', () => ({ a: null })?.a?.b ?? 'fallback');
    t('nullish', () => (null ?? 'n') + (0 ?? 'z') + ('' ?? 'e'));
    t('destructuring', () => { const { a, b = 2 } = { a: 1 }; const [x, ...rest] = [1, 2, 3]; return `${a},${b},${x},${rest}`; });
    t('spread', () => [...[1, 2], ...[3]].join(','));
    t('template_literal', () => `sum=${1 + 2}`);
    t('Map_Set', () => { const m = new Map([['k', 1]]); const s = new Set([1, 1, 2]); return `${m.get('k')},${s.size}`; });
    t('Symbol', () => typeof Symbol('x'));
    t('async_fn', () => (async () => 7)() instanceof Promise);
    t('promise_all', () => 'pending-promise-not-awaited');
    out.promise_all = await Promise.all([1, 2]).then((v) => v.join(','));
    return out;
  });
  // promise_all returns a Promise — evaluate awaits it; stringify.
  console.log(JSON.stringify(r, null, 1));
  await browser.close();
} catch (error) {
  console.error(`[jscompat-probe] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
