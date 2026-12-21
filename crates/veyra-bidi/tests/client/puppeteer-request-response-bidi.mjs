// M170 gate — `Request` / `Response` constructors +
// statics, `Response.blob()` / `arrayBuffer()`,
// `fetch(Request)`, and the Headers guard wiring (M166 D3,
// chain item 14).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixtures
// in-script (M146/M165 pattern): main origin serves `/blank`
// (page), `/echo` (200, `no-store`, JSON
// `{method, headers, body}`), `/json` (200,
// `application/json`, `{"hello":"world"}`); a second origin
// answers every request with
// `Access-Control-Allow-Origin: *`.
//
// Live-spec pins (WHATWG Fetch, read 2026-12-06 from the
// live `.bs` text, `~/workspace/m170-logs/fetch.bs`):
// - Request input: a string parses against the document
//   base (failure -> TypeError); a URL with credentials ->
//   TypeError; a Request input is copied field-by-field.
// - `init.window` present and non-null -> TypeError;
//   `mode: "navigate"` -> TypeError; `cache:
//   "only-if-cached"` with a mode other than
//   `"same-origin"` -> TypeError; forbidden methods
//   (CONNECT / TRACE / TRACK) and non-tokens -> TypeError,
//   then normalize (uppercase).
// - GET/HEAD + any body (init or input) -> TypeError; a
//   USED input body does NOT throw when `init.body`
//   replaces it.
// - Headers: `init.headers`, when present, REPLACES the
//   copied headers (not appended); when absent, the copied
//   headers are re-filled through the guard (sanitized).
//   Guard `"request"` drops forbidden headers silently
//   (Cookie, X-HTTP-Method-Override: TRACE) and keeps
//   X-HTTP-Method-Override: DELETE; guard
//   `"request-no-cors"` drops non-safelisted names/values.
// - `Response`: status outside 200-599 -> RangeError;
//   a non reason-phrase `statusText` -> TypeError; a body
//   with a null-body status (101/103/204/205/304) ->
//   TypeError. `statusText` defaults to `""` (NOT the
//   reason phrase) for constructed responses.
// - `Response.error()`: type `"error"`, status 0, guard
//   `"immutable"`; `redirect(url, status)`: parse with the
//   API base URL, non-redirect status -> RangeError,
//   `Location` set, guard `"immutable"`; `json(data, init)`:
//   circular -> TypeError.
// - `Response.blob()` / `arrayBuffer()` consume, then a
//   Blob whose type is the response's `Content-Type` / an
//   ArrayBuffer copy.
// - `fetch(Request)`: the effective request is (input,
//   init); `fetch(request, init)` overrides method,
//   headers (REPLACE), body.
//
// Negctl vs the M169 binary: 0/28 (every check touches
// `Request`, the `Response` constructor/statics, or the
// `fetch(Request)` path — none of which exists there;
// `install_response` was never called before M170, so
// even `new Response()` is absent on M169).
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-request-response-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const noStore = { 'cache-control': 'no-store' };
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  if (p === '/blank') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
  } else if (p === '/echo') {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      res.writeHead(200, { 'content-type': 'application/json', ...noStore });
      res.end(JSON.stringify({
        method: req.method,
        headers: req.headers,
        body: Buffer.concat(chunks).toString('utf8'),
      }));
    });
  } else if (p === '/json') {
    res.writeHead(200, { 'content-type': 'application/json', ...noStore });
    res.end(JSON.stringify({ hello: 'world' }));
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

// Second origin: every response carries
// `Access-Control-Allow-Origin: *` so the CORS check passes.
const xorigin = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  if (req.method === 'OPTIONS') {
    res.writeHead(200, {
      'access-control-allow-origin': '*',
      'access-control-allow-methods': 'GET, POST, PUT',
      'access-control-allow-headers': '*',
      ...noStore,
    });
    res.end();
    return;
  }
  res.writeHead(200, { 'content-type': 'text/plain', 'access-control-allow-origin': '*', ...noStore });
  res.end('x-ok');
});
await new Promise((resolve) => xorigin.listen(0, '127.0.0.1', resolve));
const xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

// `throws(name)` — the snippet throws a `TypeError` /
// `RangeError` with that name (or nothing at all).
const throws = (src, name) => `(async () => {
  try {
    ${src}
    return { ok: false, detail: 'did not throw' };
  } catch (e) {
    const ok = e.name === ${JSON.stringify(name)};
    return { ok, detail: ok ? '' : 'threw ' + e.name + ': ' + e.message };
  }
})()`;

const CHECKS = [
  {
    name: '1 Request defaults + instanceof + [SameObject] headers',
    src: `(async () => {
      try {
        const r = new Request('/echo');
        const ok = r instanceof Request
          && Object.getPrototypeOf(r) === Request.prototype
          && Request.prototype.constructor === Request
          && r.method === 'GET'
          && r.url === ${JSON.stringify(origin)} + '/echo'
          && r.headers instanceof Headers
          && r.headers === r.headers
          && r.headers.get('x-custom') === null
          && r.destination === ''
          && r.referrer === 'about:client'
          && r.referrerPolicy === ''
          && r.mode === 'cors'
          && r.credentials === 'same-origin'
          && r.cache === 'default'
          && r.redirect === 'follow'
          && r.integrity === ''
          && r.keepalive === false
          && r.isReloadNavigation === false
          && r.isHistoryNavigation === false
          && r.signal instanceof AbortSignal
          && r.signal.aborted === false
          && r.duplex === undefined
          && r.bodyUsed === false;
        return { ok, detail: ok ? '' : 'method=' + r.method + ' url=' + r.url + ' mode=' + r.mode + ' referrer=' + r.referrer + ' duplex=' + r.duplex };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 URL parse failure + credentials URL + no args -> TypeError',
    src: `(async () => {
      try {
        const cases = [
          () => new Request('://bad'),
          () => new Request('http://user:pass@127.0.0.1/x'),
          () => new Request('http://user@127.0.0.1/x'),
          () => new Request(),
        ];
        for (const fn of cases) {
          try { fn(); return { ok: false, detail: 'a case did not throw' }; }
          catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'threw ' + e.name }; }
        }
        return { ok: true };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 window non-null -> TypeError, window null OK',
    src: `(async () => {
      try {
        try { new Request('/echo', { window: {} }); return { ok: false, detail: 'window:{} did not throw' }; }
        catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'window:{} threw ' + e.name }; }
        const r = new Request('/echo', { window: null });
        return { ok: r.method === 'GET', detail: '' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '4 mode navigate -> TypeError, unknown mode -> TypeError, only-if-cached needs same-origin',
    src: `(async () => {
      try {
        const bad = [
          () => new Request('/echo', { mode: 'navigate' }),
          () => new Request('/echo', { mode: 'bogus' }),
          () => new Request('/echo', { cache: 'only-if-cached', mode: 'cors' }),
          () => new Request('/echo', { cache: 'only-if-cached' }),
        ];
        for (const fn of bad) {
          try { fn(); return { ok: false, detail: 'a bad case did not throw' }; }
          catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'bad case threw ' + e.name }; }
        }
        const r = new Request('/echo', { cache: 'only-if-cached', mode: 'same-origin' });
        const ok = r.cache === 'only-if-cached' && r.mode === 'same-origin';
        return { ok, detail: ok ? '' : 'cache=' + r.cache + ' mode=' + r.mode };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 forbidden methods -> TypeError, normalization get->GET, bad method -> TypeError',
    src: `(async () => {
      try {
        for (const m of ['CONNECT', 'TRACE', 'TRACK', 'trace', 'Bad Method', 'GET/POST']) {
          try { new Request('/echo', { method: m }); return { ok: false, detail: m + ' did not throw' }; }
          catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: m + ' threw ' + e.name }; }
        }
        const a = new Request('/echo', { method: 'get' });
        const b = new Request('/echo', { method: 'X-Custom' });
        const ok = a.method === 'GET' && b.method === 'X-Custom';
        return { ok, detail: ok ? '' : 'get->' + a.method + ' X-Custom->' + b.method };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 GET + body -> TypeError (init, input, init+input); used input body replaced OK',
    src: `(async () => {
      try {
        const bad = [
          () => new Request('/echo', { body: 'x' }),
          () => new Request(new Request('/echo', { method: 'POST', body: 'x' }), { method: 'GET' }),
          () => new Request(new Request('/echo', { method: 'POST', body: 'x' }), { method: 'GET', body: 'y' }),
        ];
        for (const fn of bad) {
          try { fn(); return { ok: false, detail: 'a bad case did not throw' }; }
          catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'bad case threw ' + e.name }; }
        }
        const used = new Request('/echo', { method: 'POST', body: 'x' });
        await used.text();
        const replaced = new Request(used, { method: 'POST', body: 'y' });
        const t = await replaced.text();
        const ok = t === 'y';
        return { ok, detail: ok ? '' : 'replaced text=' + JSON.stringify(t) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '7 headers fill (record/Headers/sequence) + guard (Cookie dropped, X-HTTP-Method-Override value-aware) + bad name throws',
    src: `(async () => {
      try {
        const a = new Request('/echo', { headers: { 'X-Custom': '1', 'Cookie': 'a=b' } });
        const b = new Request('/echo', { headers: new Headers({ 'X-H': '2' }) });
        const c = new Request('/echo', { headers: [['X-S1', 'a'], ['X-S2', 'b']] });
        const d = new Request('/echo', { headers: { 'X-HTTP-Method-Override': 'TRACE' } });
        const e = new Request('/echo', { headers: { 'X-HTTP-Method-Override': 'DELETE' } });
        const ok = a.headers.get('x-custom') === '1' && a.headers.get('cookie') === null
          && b.headers.get('x-h') === '2'
          && c.headers.get('x-s1') === 'a' && c.headers.get('x-s2') === 'b'
          && d.headers.get('x-http-method-override') === null
          && e.headers.get('x-http-method-override') === 'DELETE';
        if (!ok) return { ok: false, detail: 'a=' + a.headers.get('x-custom') + '/' + a.headers.get('cookie') + ' d=' + d.headers.get('x-http-method-override') + ' e=' + e.headers.get('x-http-method-override') };
        try { new Request('/echo', { headers: { 'Bad Name': 'x' } }); return { ok: false, detail: 'bad name did not throw' }; }
        catch (err) { if (err.name !== 'TypeError') return { ok: false, detail: 'bad name threw ' + err.name }; }
        return { ok: true };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '8 no-cors: PUT -> TypeError; guard drops X-Custom + application/json, keeps Accept + text/plain',
    src: `(async () => {
      try {
        try { new Request('/echo', { mode: 'no-cors', method: 'PUT' }); return { ok: false, detail: 'no-cors PUT did not throw' }; }
        catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'no-cors PUT threw ' + e.name }; }
        const a = new Request('/echo', { mode: 'no-cors', headers: { 'X-Custom': '1', 'Accept': 'text/html', 'Content-Type': 'application/json' } });
        const b = new Request('/echo', { mode: 'no-cors', headers: { 'Content-Type': 'text/plain' } });
        const p = new Request('/echo', { mode: 'no-cors', method: 'POST' });
        const ok = a.headers.get('x-custom') === null
          && a.headers.get('accept') === 'text/html'
          && a.headers.get('content-type') === null
          && b.headers.get('content-type') === 'text/plain'
          && p.method === 'POST';
        return { ok, detail: ok ? '' : 'a=' + a.headers.get('x-custom') + '/' + a.headers.get('accept') + '/' + a.headers.get('content-type') + ' b=' + b.headers.get('content-type') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 Request-from-Request copy + init override (method, headers REPLACE, credentials inherited, body kept)',
    src: `(async () => {
      try {
        const base = new Request('/echo', { method: 'POST', headers: { 'X-A': '1' }, body: 'hi', credentials: 'include' });
        const copy = new Request(base, { method: 'PUT', headers: { 'X-B': '2' } });
        const t = await copy.text();
        const ok = copy.method === 'PUT'
          && copy.url === base.url
          && copy.headers.get('x-a') === null
          && copy.headers.get('x-b') === '2'
          && copy.credentials === 'include'
          && t === 'hi'
          && base.method === 'POST'
          && base.headers.get('x-a') === '1';
        return { ok, detail: ok ? '' : 'method=' + copy.method + ' x-a=' + copy.headers.get('x-a') + ' x-b=' + copy.headers.get('x-b') + ' cred=' + copy.credentials + ' text=' + JSON.stringify(t) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 init.headers REPLACES input headers (not appended)',
    src: `(async () => {
      try {
        const base = new Request('/echo', { method: 'POST', headers: { 'X-A': '1', 'X-B': '2' }, body: 'x' });
        const copy = new Request(base, { headers: { 'X-C': '3' } });
        const ok = copy.headers.get('x-a') === null
          && copy.headers.get('x-b') === null
          && copy.headers.get('x-c') === '3'
          && (await copy.text()) === 'x';
        return { ok, detail: ok ? '' : 'x-a=' + copy.headers.get('x-a') + ' x-b=' + copy.headers.get('x-b') + ' x-c=' + copy.headers.get('x-c') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 clone() independence + used-body clone -> TypeError + both consumable',
    src: `(async () => {
      try {
        const r = new Request('/echo', { method: 'POST', body: 'abc', headers: { 'X-A': '1' } });
        const c = r.clone();
        const okClone = c !== r && c instanceof Request
          && c.method === 'POST' && c.headers.get('x-a') === '1';
        c.headers.set('X-A', '2');
        const independent = r.headers.get('x-a') === '1' && c.headers.get('x-a') === '2';
        const tc = await c.text();
        const tr = await r.text();
        if (!okClone || !independent || tc !== 'abc' || tr !== 'abc') {
          return { ok: false, detail: 'clone=' + okClone + ' indep=' + independent + ' tc=' + JSON.stringify(tc) + ' tr=' + JSON.stringify(tr) };
        }
        try { r.clone(); return { ok: false, detail: 'clone of used did not throw' }; }
        catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'clone of used threw ' + e.name }; }
        return { ok: true };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 bodyUsed + text/json/blob/arrayBuffer round-trips + null-body text() twice OK',
    src: `(async () => {
      try {
        const r1 = new Request('/echo', { method: 'POST', body: 'hello' });
        const t1 = await r1.text();
        const used1 = r1.bodyUsed === true;
        let secondRejected = false;
        try { await r1.text(); } catch (e) { secondRejected = e.name === 'TypeError'; }
        const r2 = new Request('/echo', { method: 'POST', body: '{"a":1}' });
        const j2 = await r2.json();
        const r3 = new Request('/echo', { method: 'POST', body: 'xyz' });
        const b3 = await r3.blob();
        const r4 = new Request('/echo', { method: 'POST', body: 'ab' });
        const ab4 = await r4.arrayBuffer();
        const r5 = new Request('/echo');
        const t5a = await r5.text();
        const t5b = await r5.text();
        const ok = t1 === 'hello' && used1 && secondRejected
          && j2 && j2.a === 1
          && b3.size === 3 && b3.type === 'text/plain;charset=utf-8'
          && ab4.byteLength === 2
          && t5a === '' && t5b === '' && r5.bodyUsed === false;
        return { ok, detail: ok ? '' : 't1=' + JSON.stringify(t1) + ' used1=' + used1 + ' secondRejected=' + secondRejected + ' j2=' + JSON.stringify(j2) + ' b3=' + b3.size + '/' + b3.type + ' ab4=' + ab4.byteLength + ' t5=' + JSON.stringify(t5a) + '/' + JSON.stringify(t5b) + ' used5=' + r5.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '13 double-consume: text() then json() rejects TypeError',
    src: `(async () => {
      try {
        const r = new Request('/echo', { method: 'POST', body: 'hello' });
        await r.text();
        try { await r.json(); return { ok: false, detail: 'second consume did not reject' }; }
        catch (e) { return { ok: e.name === 'TypeError', detail: e.name === 'TypeError' ? '' : 'rejected with ' + e.name }; }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 signal: init.signal used (same object), aborted signal aborts fetch(request) with AbortError',
    src: `(async () => {
      try {
        const c = new AbortController();
        const req = new Request('/echo', { signal: c.signal });
        if (req.signal !== c.signal) return { ok: false, detail: 'signal is not the same object' };
        c.abort();
        if (req.signal.aborted !== true) return { ok: false, detail: 'signal not aborted' };
        try { await fetch(req); return { ok: false, detail: 'fetch did not reject' }; }
        catch (e) { return { ok: e.name === 'AbortError', detail: e.name === 'AbortError' ? '' : 'fetch rejected with ' + e.name }; }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '15 referrer: "" -> "", same-origin kept, cross-origin -> about:client, default about:client',
    src: `(async () => {
      try {
        const d = new Request('/echo');
        const e = new Request('/echo', { referrer: '' });
        const s = new Request('/echo', { referrer: ${JSON.stringify(origin)} + '/other' });
        const x = new Request('/echo', { referrer: 'https://example.com/' });
        const a = new Request('/echo', { referrer: 'about:client' });
        const ok = d.referrer === 'about:client'
          && e.referrer === ''
          && s.referrer === ${JSON.stringify(origin)} + '/other'
          && x.referrer === 'about:client'
          && a.referrer === 'about:client';
        return { ok, detail: ok ? '' : 'd=' + d.referrer + ' e=' + JSON.stringify(e.referrer) + ' s=' + s.referrer + ' x=' + x.referrer + ' a=' + a.referrer };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

CHECKS.push(
  {
    name: '16 Response ctor defaults: 200, statusText "", ok, type default, url "", redirected false',
    src: `(async () => {
      try {
        const r = new Response();
        const r2 = new Response('hi');
        const ok = r instanceof Response
          && Object.getPrototypeOf(r) === Response.prototype
          && Response.prototype.constructor === Response
          && r.status === 200 && r.statusText === '' && r.ok === true
          && r.type === 'default' && r.url === '' && r.redirected === false
          && r.headers instanceof Headers && r.headers.get('content-type') === null
          && r.bodyUsed === false
          && r2.statusText === '' && (await r2.text()) === 'hi'
          && (await r.text()) === '';
        return { ok, detail: ok ? '' : 'status=' + r.status + ' statusText=' + JSON.stringify(r.statusText) + ' type=' + r.type + ' url=' + JSON.stringify(r.url) + ' r2.statusText=' + JSON.stringify(r2.statusText) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '17 Response ctor errors: status 199/600/101 -> RangeError, bad statusText -> TypeError, 204+body -> TypeError, 204 null OK',
    src: `(async () => {
      try {
        const range = [
          () => new Response('x', { status: 199 }),
          () => new Response('x', { status: 600 }),
          () => new Response('x', { status: 101 }),
        ];
        for (const fn of range) {
          try { fn(); return { ok: false, detail: 'a range case did not throw' }; }
          catch (e) { if (e.name !== 'RangeError') return { ok: false, detail: 'range case threw ' + e.name }; }
        }
        const type = [
          () => new Response('x', { statusText: 'Bad\\nText' }),
          () => new Response('x', { statusText: 'Bad\\u0001Text' }),
          () => new Response('x', { status: 204 }),
        ];
        for (const fn of type) {
          try { fn(); return { ok: false, detail: 'a type case did not throw' }; }
          catch (e) { if (e.name !== 'TypeError') return { ok: false, detail: 'type case threw ' + e.name }; }
        }
        const r = new Response(null, { status: 204 });
        const ok = r.status === 204 && (await r.text()) === '';
        return { ok, detail: ok ? '' : '204 null text=' + JSON.stringify(await r.text()) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '18 Response body + init headers + default Content-Type (string -> text/plain;charset=UTF-8, caller wins, Set-Cookie dropped)',
    src: `(async () => {
      try {
        const a = new Response('hello');
        const b = new Response('hello', { headers: { 'Content-Type': 'text/html' } });
        const c = new Response('hello', { headers: { 'Set-Cookie': 'a=b', 'X-A': '1' } });
        const ok = a.headers.get('content-type') === 'text/plain;charset=UTF-8'
          && (await a.text()) === 'hello'
          && b.headers.get('content-type') === 'text/html'
          && c.headers.get('set-cookie') === null
          && c.headers.get('x-a') === '1';
        return { ok, detail: ok ? '' : 'a=' + a.headers.get('content-type') + ' b=' + b.headers.get('content-type') + ' c=' + c.headers.get('set-cookie') + '/' + c.headers.get('x-a') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '19 statics: error/redirect/json (incl. RangeError, TypeError, circular, immutable error headers)',
    src: `(async () => {
      try {
        const e = Response.error();
        const eOk = e.status === 0 && e.statusText === '' && e.ok === false
          && e.type === 'error' && e.url === '' && e.redirected === false;
        let eImmutable = false;
        try { e.headers.set('X-A', '1'); } catch (err) { eImmutable = err.name === 'TypeError'; }
        const rd = Response.redirect('/echo');
        const rdOk = rd.status === 302 && rd.headers.get('location') === ${JSON.stringify(origin)} + '/echo'
          && rd.type === 'default' && rd.ok === false;
        const rd301 = Response.redirect('/echo', 301);
        let rdBad = false;
        try { Response.redirect('/echo', 200); } catch (err) { rdBad = err.name === 'RangeError'; }
        let rdUrl = false;
        try { Response.redirect('://bad'); } catch (err) { rdUrl = err.name === 'TypeError'; }
        const j = Response.json({ a: 1 });
        const jOk = j.status === 200 && j.headers.get('content-type') === 'application/json'
          && (await j.text()) === '{"a":1}';
        const ju = Response.json(undefined);
        const juOk = (await ju.text()) === 'undefined';
        let circ = false;
        const o = {}; o.self = o;
        try { Response.json(o); } catch (err) { circ = err.name === 'TypeError'; }
        const ok = eOk && eImmutable && rdOk && rd301.status === 301 && rdBad && rdUrl && jOk && juOk && circ;
        return { ok, detail: ok ? '' : 'e=' + eOk + '/' + eImmutable + ' rd=' + rdOk + ' rd301=' + rd301.status + ' rdBad=' + rdBad + ' rdUrl=' + rdUrl + ' j=' + jOk + ' ju=' + juOk + ' circ=' + circ };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '20 Response blob()/arrayBuffer() + type from Content-Type',
    src: `(async () => {
      try {
        const r = new Response('abc', { headers: { 'Content-Type': 'text/html' } });
        const b = await r.blob();
        const r2 = new Response('abc');
        const ab = await r2.arrayBuffer();
        const r3 = new Response('abc');
        const b3 = await r3.blob();
        const ok = b.size === 3 && b.type === 'text/html'
          && ab.byteLength === 3
          && b3.type === 'text/plain;charset=utf-8';
        return { ok, detail: ok ? '' : 'b=' + b.size + '/' + b.type + ' ab=' + ab.byteLength + ' b3=' + b3.type };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '21 Response clone() preserves statusText "" + guard (clone mutable, error clone stays immutable)',
    src: `(async () => {
      try {
        const r = new Response('hi', { status: 201, statusText: 'Custom', headers: { 'X-A': '1' } });
        const c = r.clone();
        c.headers.set('X-A', '2');
        const ok = c !== r && c instanceof Response
          && c.status === 201 && c.statusText === 'Custom'
          && c.headers.get('x-a') === '2' && r.headers.get('x-a') === '1'
          && (await c.text()) === 'hi' && (await r.text()) === 'hi';
        if (!ok) return { ok: false, detail: 'status=' + c.status + ' statusText=' + JSON.stringify(c.statusText) + ' x-a=' + c.headers.get('x-a') + '/' + r.headers.get('x-a') };
        const e = Response.error();
        const ec = e.clone();
        let threw = false;
        try { ec.headers.set('X-A', '1'); } catch (err) { threw = err.name === 'TypeError'; }
        return { ok: threw, detail: threw ? '' : 'error clone headers mutable' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '22 fetch(new Request(...)) GET + POST with body + custom header, echo round-trip',
    src: `(async () => {
      try {
        const g = await fetch(new Request('/echo'));
        const gj = await g.json();
        const p = await fetch(new Request('/echo', { method: 'POST', headers: { 'X-Test': 'yes' }, body: 'hello' }));
        const pj = await p.json();
        const ok = g.status === 200 && gj.method === 'GET' && gj.body === ''
          && p.status === 200 && pj.method === 'POST'
          && pj.headers['x-test'] === 'yes' && pj.body === 'hello';
        return { ok, detail: ok ? '' : 'get=' + JSON.stringify(gj) + ' post=' + JSON.stringify(pj) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '23 fetch(request, init) overrides method + headers REPLACE + body; base unchanged',
    src: `(async () => {
      try {
        const base = new Request('/echo', { method: 'POST', headers: { 'X-A': '1' }, body: 'orig' });
        const r = await fetch(base, { method: 'PUT', headers: { 'X-B': '2' }, body: 'new' });
        const j = await r.json();
        const ok = j.method === 'PUT' && j.headers['x-a'] === undefined
          && j.headers['x-b'] === '2' && j.body === 'new'
          && base.method === 'POST' && base.headers.get('x-a') === '1';
        return { ok, detail: ok ? '' : JSON.stringify(j) + ' base=' + base.method + '/' + base.headers.get('x-a') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '24 fetch(new Request(xOrigin, {mode:"no-cors"})) -> opaque (status 0, type opaque)',
    src: `(async () => {
      try {
        const r = await fetch(new Request(${JSON.stringify(xOrigin)} + '/x24', { mode: 'no-cors' }));
        const ok = r.status === 0 && r.type === 'opaque';
        return { ok, detail: ok ? '' : 'status=' + r.status + ' type=' + r.type };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '25 instanceof + proto identity for both globals; plain-call Request()/Response() -> TypeError',
    src: `(async () => {
      try {
        const okTypes = typeof Request === 'function' && typeof Response === 'function';
        const r = new Request('/echo');
        const s = new Response();
        const okInst = r instanceof Request && Object.getPrototypeOf(r) === Request.prototype
          && Request.prototype.constructor === Request
          && s instanceof Response && Object.getPrototypeOf(s) === Response.prototype
          && Response.prototype.constructor === Response;
        let plainReq = false;
        try { Request('/echo'); } catch (e) { plainReq = e.name === 'TypeError'; }
        let plainRes = false;
        try { Response(); } catch (e) { plainRes = e.name === 'TypeError'; }
        const ok = okTypes && okInst && plainReq && plainRes;
        return { ok, detail: ok ? '' : 'types=' + okTypes + ' inst=' + okInst + ' plainReq=' + plainReq + ' plainRes=' + plainRes };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '26 duplex "half" reflected, "full" -> TypeError, default undefined',
    src: `(async () => {
      try {
        const a = new Request('/echo', { duplex: 'half' });
        const d = new Request('/echo');
        let threw = false;
        try { new Request('/echo', { duplex: 'full' }); } catch (e) { threw = e.name === 'TypeError'; }
        const ok = a.duplex === 'half' && d.duplex === undefined && threw;
        return { ok, detail: ok ? '' : 'a=' + a.duplex + ' d=' + d.duplex + ' threw=' + threw };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '27 Response ctor with URLSearchParams/FormData/Blob/ArrayBuffer bodies + text() round-trip',
    src: `(async () => {
      try {
        const a = new Response(new URLSearchParams({ a: '1' }));
        const ta = await a.text();
        const aCt = a.headers.get('content-type');
        const fd = new FormData();
        fd.append('k', 'v');
        const b = new Response(fd);
        const tb = await b.text();
        const bCt = b.headers.get('content-type');
        const c = new Response(new Blob(['abc'], { type: 'text/html' }));
        const tc = await c.text();
        const d = new Response(new Uint8Array([65, 66]));
        const td = await d.text();
        const ok = ta === 'a=1' && aCt === 'application/x-www-form-urlencoded'
          && tb.startsWith('--') && tb.includes('name="k"') && bCt !== null && bCt.startsWith('multipart/form-data; boundary=')
          && tc === 'abc' && c.headers.get('content-type') === 'text/html'
          && td === 'AB';
        return { ok, detail: ok ? '' : 'a=' + JSON.stringify(ta) + '/' + aCt + ' b=' + JSON.stringify(tb.slice(0, 60)) + '/' + bCt + ' c=' + JSON.stringify(tc) + ' d=' + JSON.stringify(td) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '28 Response statusText: constructed custom kept, fetch response uses the reason phrase',
    src: `(async () => {
      try {
        const c = new Response('x', { status: 201, statusText: 'Created!' });
        const r = await fetch('/echo');
        const ok = c.statusText === 'Created!' && r.status === 200 && r.statusText === 'OK' && r.ok === true;
        return { ok, detail: ok ? '' : 'c=' + JSON.stringify(c.statusText) + ' fetch=' + r.status + '/' + JSON.stringify(r.statusText) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
);

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[request-response] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M169 gate.)
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort };
}

let code = 0;
let server = null;
let bidiBrowser = null;
let cdpBrowser = null;
try {
  const both = await startBoth();
  server = both.server;

  // Puppeteer over BiDi owns the main tab; Playwright over
  // CDP attaches to that same tab.
  bidiBrowser = await puppeteer.connect({ browserWSEndpoint: both.bidiWs, protocol: 'webDriverBiDi' });
  const page = await bidiBrowser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/blank`, { timeout: 15_000 });

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = cdpCtx.pages().find((p) => p.url().includes('/blank'));
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);
  cdpPage.setDefaultTimeout(30_000);

  // One evaluate per driver; a snippet that throws at the
  // driver level (not inside the snippet) is a failure with
  // the driver error as the detail.
  const runOne = async (pg, c) => {
    try {
      const r = await pg.evaluate(c.src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };

  for (const c of CHECKS) {
    const bidi = await runOne(page, c);
    const cdp = await runOne(cdpPage, c);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[request-response] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
  xorigin.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
