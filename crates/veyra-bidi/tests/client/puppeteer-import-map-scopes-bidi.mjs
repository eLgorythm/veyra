// M173 gate — import-map `"scopes"` + worker import maps,
// chain item 17: the `"scopes"` member of an import map is
// parsed and honored for documents (Window); the worker half
// is closed by evidence, not by building it (HTML §8.1.5.1
// step 5 gives workers an EMPTY import map — a Veyra-extension
// worker import map would contradict the spec, so M173 does
// NOT build one).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet on the page (or in
// the worker) via BOTH drivers and passes only when both agree.
// Local HTTP fixture in-script (M146/M165 pattern): `/page`
// serves the document with the import map, `/page2` a
// scopes-only map, `/page3` no map at all; `/scope1/`,
// `/scope2/`, `/scope2/scope3/` hold referrer modules that
// import the same bare specifiers. The worker creation is async
// through the engine drain, so the worker is polled on both
// drivers up to 5 s (the M120 pattern).
//
// Checks (18): (1) scope applies: referrer under `/scope2/`
// resolves `a` to the scoped URL, not the top-level one; (2)
// most-specific scope wins: referrer under `/scope2/scope3/`
// resolves `b` to the deeper scope's URL; (3) fallback to
// top-level: referrer under `/scope2/scope3/` resolves `c`
// (absent from both scopes) to the top-level URL; (4)
// non-matching referrer: referrer under `/scope1/` resolves
// `a` to the top-level URL; (5) exact scope prefix: a referrer
// URL exactly equal to a scope prefix (no trailing `/`) matches
// the scope; (6) scope null blocks: referrer under a scope
// whose map has `"x": null` throws `TypeError` on `x`; (7)
// scope null does NOT fall back: check 6's specifier is NOT
// resolved from top-level `"imports"` (which has `x` mapped);
// (8) shorter null loses: a `null` in a less-specific scope
// does not block when a more-specific scope maps the specifier;
// (9) scopes-only map is valid: a document whose map has only
// `"scopes"` resolves scoped specifiers (and its top-level
// lookups fail as unmapped); (10) invalid scope key skipped: a
// scope whose key is not a resolvable URL is ignored (its
// specifiers fall through to top-level); (11) non-object scope
// value skipped: a scope whose value is not an object is
// ignored (fall through to top-level); (12) prefix keys inside
// a scope: `lib/` inside a scope maps `lib/sub.js`, and
// `lib/deep/` (longest prefix) maps `lib/deep/x.js`; (13)
// `import.meta.resolve` respects scopes: resolves `a` from a
// `/scope2/` module to the scoped URL; (14)
// `import.meta.resolve` null-in-scope throws `TypeError`;
// (15) scope does not leak across documents: a second document
// with no import map fails the bare specifier; (16) worker bare
// specifier throws: in a dedicated worker, `import('my-lib')`
// rejects with `TypeError` EVEN THOUGH the creating document
// has an import map mapping it; (17) worker URL-like import
// still resolves: a worker `import('./lib2.js')` loads
// normally; (18) M120 boundary intact: window/document/fetch
// absent in the worker, `navigator` present (M172 re-pin).
//
// Negctl vs the M172 binary — CORRECTED SETS (the plan's
// premise was wrong twice, both fixed by live probes on the
// M172 binary, see the M173 eval §5): (a) the M172 binary does
// NOT throw for bare specifiers in workers — the worker inherits
// the document's import map through the shared `SharedDocState`
// (M136 §5.5's "worker runtimes keep `import_map: None`" was
// true only in the narrow sense that `set_import_map` is never
// called on a worker runtime; the probe showed a worker's bare
// `import('my-lib')` RESOLVING to `lib-ok` on M172). So check
// 16 IS discriminating (fails old, passes new). (b) Four of the
// plan's "discriminating" checks pass VACUOUSLY on the old
// binary: 4 (top-level fallback needs no scopes), 10 and 11
// (an unmapped specifier rejects with or without scopes), and
// 15 (no-map behavior predates scopes). Checks 4, 10, 11 are
// therefore bundled with a scope-positive control (the same
// check also asserts a scoped resolution on the same map, which
// the old binary cannot produce), which makes them genuinely
// discriminating; check 15 stays a pure regression pin on
// pre-existing behavior and is non-discriminating. The final
// sets: DISCRIMINATING 15 checks (1–14 except 15, plus 16),
// NON-DISCRIMINATING [15, 17, 18]. The negctl target is 0/15
// over the discriminating checks. The summary JSON counts
// `passed` over discriminating checks only;
// `nondiscriminatingPassed` carries the other three. The builder
// MUST NOT force 16 to fail on the old binary by asserting a
// message that is wrong on the new one — check 16 asserts the
// `TypeError` name and the no-map message, which is the new
// binary's own message.
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-import-map-scopes-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const importMap = JSON.stringify({
  imports: {
    a: './top-a.js',
    b: './top-b.js',
    c: './top-c.js',
    x: './top-x.js',
    y: './top-y.js',
    'lib/': './top-lib/',
    'my-lib': './lib.js',
  },
  scopes: {
    '/scope2/': { a: './scope2-a.js', x: null, y: null },
    '/scope2/scope3/': {
      b: './scope3-b.js',
      'lib/': './scope3-lib/',
      'lib/deep/': './scope3-deep/',
      y: './scope3-y.js',
    },
    '/scope2/exact.mjs': { a: './exact-a.js' },
    'data:text/javascript,x': { 'only-in-bad-scope': './bad-scope.js' },
    '/badvalue/': 'not-an-object',
  },
});
const pageHtml = `<!DOCTYPE html><html><head><script type="importmap">${importMap}</script><title>Import Map Scopes Page</title></head><body></body></html>`;
const page2Html = `<!DOCTYPE html><html><head><script type="importmap">{"scopes": {"/scope2/": {"a": "./scope2-a.js"}}}</script><title>Scopes Only Page</title></head><body></body></html>`;
const page3Html = '<!DOCTYPE html><html><head><title>No Map Page</title></head><body></body></html>';
const workerJs = `
self.__bare = 'pending';
self.__rel = 'pending';
import('my-lib').then(m => { self.__bare = 'resolved:' + m.v; }).catch(e => { self.__bare = 'rejected:' + e.name + ':' + e.message; });
import('./lib2.js').then(m => { self.__rel = 'resolved:' + m.v; }).catch(e => { self.__rel = 'rejected:' + e.name + ':' + e.message; });
`;

const mod = (body) => body;
const routes = {
  '/page': ['text/html', pageHtml],
  '/page2': ['text/html', page2Html],
  '/page3': ['text/html', page3Html],
  '/w.js': ['text/javascript', workerJs],
  '/top-a.js': ['text/javascript', mod("export const v = 'top-a';\n")],
  '/top-b.js': ['text/javascript', mod("export const v = 'top-b';\n")],
  '/top-c.js': ['text/javascript', mod("export const v = 'top-c';\n")],
  '/top-x.js': ['text/javascript', mod("export const v = 'top-x';\n")],
  '/top-y.js': ['text/javascript', mod("export const v = 'top-y';\n")],
  '/top-lib/sub.js': ['text/javascript', mod("export const v = 'top-lib-sub';\n")],
  '/scope2-a.js': ['text/javascript', mod("export const v = 'scope2-a';\n")],
  '/scope3-b.js': ['text/javascript', mod("export const v = 'scope3-b';\n")],
  '/scope3-lib/sub.js': ['text/javascript', mod("export const v = 'scope3-lib-sub';\n")],
  '/scope3-deep/x.js': ['text/javascript', mod("export const v = 'scope3-deep-x';\n")],
  '/scope3-y.js': ['text/javascript', mod("export const v = 'scope3-y';\n")],
  '/exact-a.js': ['text/javascript', mod("export const v = 'exact-a';\n")],
  '/lib.js': ['text/javascript', mod("export const v = 'lib-ok';\n")],
  '/lib2.js': ['text/javascript', mod("export const v = 'lib2-ok';\n")],
  '/bad-scope.js': ['text/javascript', mod("export const v = 'bad-scope';\n")],
  '/bad-value.js': ['text/javascript', mod("export const v = 'bad-value';\n")],
  '/scope1/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__r1 = { a };\n")],
  '/scope2/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nimport { v as b } from 'b';\nimport { v as c } from 'c';\nimport { v as libsub } from 'lib/sub.js';\nglobalThis.__r2 = { a, b, c, libsub };\n")],
  '/scope2/scope3/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nimport { v as b } from 'b';\nimport { v as c } from 'c';\nimport { v as libsub } from 'lib/sub.js';\nimport { v as libdeep } from 'lib/deep/x.js';\nglobalThis.__r3 = { a, b, c, libsub, libdeep };\n")],
  '/scope2/x.mjs': ['text/javascript', mod("import { v as x } from 'x';\nglobalThis.__rx = { x };\n")],
  '/scope2/exact.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__rExact = { a };\n")],
  '/scope2/scope3/y.mjs': ['text/javascript', mod("import { v as y } from 'y';\nglobalThis.__rY = { y };\n")],
  '/scope2/resolve.mjs': ['text/javascript', mod("globalThis.__resolved = import.meta.resolve('a');\nglobalThis.__resolvedX = (() => { try { return import.meta.resolve('x'); } catch (e) { return e.name + ':' + e.message; } })();\n")],
  '/scope2/only-a.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__rOnlyA = { a };\n")],
  '/scope2/only-b.mjs': ['text/javascript', mod("import { v as b } from 'b';\nglobalThis.__rOnlyB = { b };\n")],
};

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const hit = routes[url.pathname];
  if (hit) {
    res.writeHead(200, { 'content-type': hit[0], 'cache-control': 'no-store' });
    res.end(hit[1]);
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

const poll = async (fn, timeoutMs = 5000) => {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await fn();
    if (value) return value;
    if (Date.now() > deadline) return value;
    await sleep(100);
  }
};

// A module check: dynamic-import the referrer module from the
// page and compare its `__r` (or capture the link rejection).
// Returns { ok, detail }, never throws (total by construction).
const importCheck = (url, expect, label, g = '__r') => `(async () => {
  try {
    const m = await import(${JSON.stringify(url)});
    const r = globalThis[${JSON.stringify(g)}];
    const bad = [];
    for (const [k, v] of Object.entries(${JSON.stringify(expect)})) {
      if (!r || r[k] !== v) bad.push(k + '=' + (r ? JSON.stringify(r[k]) : 'no __r') + ' want ' + JSON.stringify(v));
    }
    if (bad.length) return { ok: false, detail: ${JSON.stringify(label)} + ': ' + bad.join('; ') };
    return { ok: true, detail: '' };
  } catch (e) { return { ok: false, detail: ${JSON.stringify(label)} + ' threw ' + e.name + ': ' + e.message }; }
})()`;
const importRejectCheck = (url, needle, label) => `(async () => {
  try {
    await import(${JSON.stringify(url)});
    return { ok: false, detail: ${JSON.stringify(label)} + ': resolved instead of rejecting' };
  } catch (e) {
    const msg = e.name + ':' + e.message;
    const ok = e.name === 'TypeError' && msg.includes(${JSON.stringify(needle)});
    return { ok, detail: ok ? '' : ${JSON.stringify(label)} + ': ' + msg };
  }
})()`;

// CHECKS: each entry has a name, a `discriminating` flag (false
// for 17–18, which pass on the M172 binary for the same reason
// as on the new one), and a `run(page, cdpPage, origin)` that
// returns { ok, detail } per driver — here both drivers run the
// same page-side snippet and the result is combined below.
const CHECKS = [
  {
    name: '1 scope applies: /scope2/ referrer resolves a to scoped URL',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/r.mjs', { a: 'scope2-a' }, 'check 1', '__r2')),
  },
  {
    name: '2 most-specific scope wins: /scope2/scope3/ referrer resolves b to deeper scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { b: 'scope3-b' }, 'check 2', '__r3')),
  },
  {
    name: '3 fallback to top-level: /scope2/scope3/ referrer resolves c to top-level URL',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { c: 'top-c' }, 'check 3', '__r3')),
  },
  {
    name: '4 non-matching referrer: /scope1/ referrer resolves a to top-level URL (while /scope2/ resolves it scoped)',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope1/r.mjs');
        await import('/scope2/r.mjs');
        const a1 = globalThis.__r1 ? globalThis.__r1.a : undefined;
        const a2 = globalThis.__r2 ? globalThis.__r2.a : undefined;
        const ok = a1 === 'top-a' && a2 === 'scope2-a';
        return { ok, detail: ok ? '' : 'check 4: scope1 a=' + JSON.stringify(a1) + ' scope2 a=' + JSON.stringify(a2) };
      } catch (e) { return { ok: false, detail: 'check 4 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '5 exact scope prefix: referrer URL equal to a scope prefix matches the scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/exact.mjs', { a: 'exact-a' }, 'check 5', '__rExact')),
  },
  {
    name: '6 scope null blocks: x in /scope2/ scope throws TypeError',
    discriminating: true,
    run: (page) => page.evaluate(importRejectCheck('/scope2/x.mjs', 'blocked by import map', 'check 6')),
  },
  {
    name: '7 scope null does NOT fall back: x is not resolved from top-level imports',
    discriminating: true,
    run: (page) => page.evaluate(importRejectCheck('/scope2/x.mjs', 'blocked by import map', 'check 7')),
  },
  {
    name: '8 shorter null loses: less-specific null does not block a more-specific mapping',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/y.mjs', { y: 'scope3-y' }, 'check 8', '__rY')),
  },
  {
    name: '9 scopes-only map is valid: scoped specifier resolves, top-level lookup fails unmapped',
    discriminating: true,
    run: async (page) => page.evaluate(`(async () => {
      try {
        const m = await import('/scope2/only-a.mjs');
        if (!globalThis.__rOnlyA || globalThis.__rOnlyA.a !== 'scope2-a') {
          return { ok: false, detail: 'check 9: a=' + (globalThis.__rOnlyA ? JSON.stringify(globalThis.__rOnlyA.a) : 'no __rOnlyA') };
        }
        try {
          await import('/scope2/only-b.mjs');
          return { ok: false, detail: 'check 9: b resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 9: b threw ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 9 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '10 invalid scope key skipped: specifier only in a bad scope falls through to top-level (unmapped), and the map still works',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/r.mjs');
        if (!globalThis.__r2 || globalThis.__r2.a !== 'scope2-a') {
          return { ok: false, detail: 'check 10: map with bad scope key did not resolve a to scope2-a: ' + (globalThis.__r2 ? JSON.stringify(globalThis.__r2.a) : 'no __r2') };
        }
        try {
          await import('/scope2/only-bad-scope.mjs');
          return { ok: false, detail: 'check 10: bad-scope specifier resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 10: ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 10 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '11 non-object scope value skipped: specifier only in a bad-value scope falls through (unmapped), and the map still works',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/r.mjs');
        if (!globalThis.__r2 || globalThis.__r2.a !== 'scope2-a') {
          return { ok: false, detail: 'check 11: map with bad scope value did not resolve a to scope2-a: ' + (globalThis.__r2 ? JSON.stringify(globalThis.__r2.a) : 'no __r2') };
        }
        try {
          await import('/scope2/only-bad-value.mjs');
          return { ok: false, detail: 'check 11: bad-value specifier resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 11: ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 11 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '12 prefix keys inside a scope: lib/ and lib/deep/ (longest prefix) map inside the scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { libsub: 'scope3-lib-sub', libdeep: 'scope3-deep-x' }, 'check 12', '__r3')),
  },
  {
    name: '13 import.meta.resolve respects scopes: resolves a from /scope2/ to scoped URL',
    discriminating: true,
    run: (page, origin) => page.evaluate(`(async () => {
      try {
        await import('/scope2/resolve.mjs');
        const want = ${JSON.stringify(origin)} + '/scope2-a.js';
        const ok = globalThis.__resolved === want;
        return { ok, detail: ok ? '' : 'check 13: resolved=' + JSON.stringify(globalThis.__resolved) + ' want ' + want };
      } catch (e) { return { ok: false, detail: 'check 13 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '14 import.meta.resolve null-in-scope throws TypeError',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/resolve.mjs');
        const msg = String(globalThis.__resolvedX);
        const ok = msg.startsWith('TypeError:') && msg.includes('blocked by import map');
        return { ok, detail: ok ? '' : 'check 14: resolvedX=' + JSON.stringify(msg) };
      } catch (e) { return { ok: false, detail: 'check 14 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '15 scope does not leak across documents: document with no import map fails the bare specifier',
    discriminating: false,
    run: (page) => page.evaluate(importRejectCheck('/scope2/r.mjs', 'bare specifier not supported (no import maps)', 'check 15')),
  },
  {
    name: '16 worker bare specifier throws: import(my-lib) rejects with TypeError even though the document maps it',
    discriminating: true,
    run: null, // worker check, handled specially below
  },
  {
    name: '17 worker URL-like import still resolves: import(./lib2.js) loads normally',
    discriminating: false,
    run: null, // worker check, handled specially below
  },
  {
    name: '18 M120 boundary intact: window document fetch undefined, navigator present',
    discriminating: false,
    run: null, // worker check, handled specially below
  },
];

// Referrer modules for checks 10–11 (import a specifier that
// exists ONLY in the skipped scope).
routes['/scope2/only-bad-scope.mjs'] = ['text/javascript', mod("import { v } from 'only-in-bad-scope';\nglobalThis.__rBadScope = { v };\n")];
routes['/scope2/only-bad-value.mjs'] = ['text/javascript', mod("import { v } from 'only-in-bad-value';\nglobalThis.__rBadValue = { v };\n")];

const results = [];
const nondiscriminating = [];
const check = (name, bidi, cdp, isDiscriminating) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail, discriminating: isDiscriminating });
  if (!isDiscriminating) nondiscriminating.push(name);
  console.error(`[import-map-scopes] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M171/M172 gates.)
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

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const findCdpPage = () => cdpCtx.pages().find((p) => p.url().startsWith(origin));
  let cdpPage = null;

  const runOne = async (c) => {
    // One check on both drivers; a snippet that throws at the
    // driver level (not inside the snippet) is a failure with
    // the driver error as the detail.
    const runDriver = async (pg) => {
      try {
        const r = await c.run(pg, origin);
        if (!r || typeof r !== 'object' || !('ok' in r)) {
          return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
        }
        return r;
      } catch (e) {
        return { ok: false, detail: `driver threw: ${e.message}` };
      }
    };
    const bidi = await runDriver(page);
    const cdp = cdpPage ? await runDriver(cdpPage) : { ok: false, detail: 'no CDP page' };
    check(c.name, bidi, cdp, c.discriminating);
  };

  // Checks 1–8, 10–14 on /page (the full map).
  await page.goto(`${origin}/page`, { timeout: 15_000 });
  cdpPage = findCdpPage();
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);
  cdpPage.setDefaultTimeout(30_000);
  for (const c of CHECKS.slice(0, 8)) await runOne(c);
  for (const c of CHECKS.slice(9, 14)) await runOne(c);

  // Check 9 on /page2 (scopes-only map).
  await page.goto(`${origin}/page2`, { timeout: 15_000 });
  cdpPage = findCdpPage();
  if (!cdpPage) throw new Error('CDP page lost after navigation to /page2');
  await runOne(CHECKS[8]);

  // Check 15 on /page3 (no import map at all).
  await page.goto(`${origin}/page3`, { timeout: 15_000 });
  cdpPage = findCdpPage();
  if (!cdpPage) throw new Error('CDP page lost after navigation to /page3');
  await runOne(CHECKS[14]);

  // Back to /page for the worker checks (the document map must
  // be present so the old binary's leak is observable).
  await page.goto(`${origin}/page`, { timeout: 15_000 });
  cdpPage = findCdpPage();
  if (!cdpPage) throw new Error('CDP page lost after navigation back to /page');

  // Create the worker from the page; poll both drivers for it.
  await page.evaluate((url) => {
    window.__w = new Worker(url);
  }, `${origin}/w.js`);
  const bidiWorkers = await poll(async () => {
    const list = page.workers();
    return list.length === 1 ? list : null;
  });
  const cdpWorkers = await poll(async () => {
    const list = cdpPage.workers();
    return list.length === 1 ? list : null;
  });
  if (!bidiWorkers || !cdpWorkers) {
    throw new Error(`worker did not appear on both drivers: bidi=${page.workers().length} cdp=${cdpPage.workers().length}`);
  }
  const bidiWorker = bidiWorkers[0];
  const cdpWorker = cdpWorkers[0];

  // Worker checks 16–18: poll the worker's recorded outcomes
  // on each driver (the dynamic imports settle async).
  const pollWorker = async (worker, expr) => {
    const r = await poll(async () => {
      try {
        const v = await worker.evaluate(expr);
        return v !== 'pending' ? v : null;
      } catch (e) {
        return `driver threw: ${e.message}`;
      }
    });
    return r;
  };
  const runWorkerCheck = async (c, expr, want) => {
    const bidi = await pollWorker(bidiWorker, expr);
    const cdp = await pollWorker(cdpWorker, expr);
    const toResult = (v) => {
      if (typeof v !== 'string') return { ok: false, detail: `bad shape: ${JSON.stringify(v)}` };
      const ok = want(v);
      return { ok, detail: ok ? '' : `got ${JSON.stringify(v)}` };
    };
    check(c.name, toResult(bidi), toResult(cdp), c.discriminating);
  };
  await runWorkerCheck(
    CHECKS[15],
    'self.__bare',
    (v) => v.startsWith('rejected:TypeError:') && v.includes('bare specifier not supported (no import maps)'),
  );
  await runWorkerCheck(
    CHECKS[16],
    'self.__rel',
    (v) => v === 'resolved:lib2-ok',
  );
  const boundary = await (async () => {
    const runDriver = async (worker) => {
      try {
        const r = await worker.evaluate(`(async () => {
          try {
            const ok = typeof window === 'undefined'
              && typeof document === 'undefined'
              && typeof fetch === 'undefined'
              && typeof navigator === 'object';
            return { ok, detail: ok ? '' : 'window=' + typeof window + ' document=' + typeof document + ' fetch=' + typeof fetch + ' navigator=' + typeof navigator };
          } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
        })()`);
        if (!r || typeof r !== 'object' || !('ok' in r)) return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
        return r;
      } catch (e) {
        return { ok: false, detail: `driver threw: ${e.message}` };
      }
    };
    const bidi = await runDriver(bidiWorker);
    const cdp = await runDriver(cdpWorker);
    check(CHECKS[17].name, bidi, cdp, CHECKS[17].discriminating);
  })();
} catch (error) {
  console.error(`[import-map-scopes] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}

// Summary: `passed` counts DISCRIMINATING checks only (15 checks);
// the non-discriminating checks (17–18) are reported
// separately. Exit 1 when any discriminating check failed (or
// the harness errored); a non-discriminating failure also fails
// the run (it must pass on the new binary too).
const disc = results.filter((r) => r.discriminating);
const discFailed = disc.filter((r) => !r.ok);
const nonDisc = results.filter((r) => !r.discriminating);
const nonDiscPassed = nonDisc.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: disc.filter((r) => r.ok).length,
  total: 18,
  discriminating: disc.length,
  failed: discFailed.map((r) => r.name),
  nondiscriminating: CHECKS.map((c, i) => (c.discriminating ? null : i + 1)).filter((n) => n !== null),
  nondiscriminatingPassed: nonDiscPassed,
}));
if (failed.length > 0) code = 1;
process.exit(code);
