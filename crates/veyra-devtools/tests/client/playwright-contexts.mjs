// Gate 1 (M42): Playwright over CDP — cookie/storage isolation
// per browser context. connectOverCDP -> default page + two
// new contexts A and B -> goto a local fixture that sets a
// cookie per context -> prove:
//   1. Each context's navigation sends ONLY its own cookie
//      (`/echo` returns the received `Cookie` header):
//      A reads `session=A`, B reads `session=B`, the default
//      context (never visited /set) reads `(none)`.
//   2. `context.cookies()` shows only that context's cookies.
//   3. `context.addCookies()` in A is visible in A only
//      (cookies + /echo); B is untouched.
//   4. `context.clearCookies()` in A empties A; B is intact.
//   5. `browser.newContext({storageState: {cookies}})`
//      restores cookies-only state (no origins — Veyra has
//      no localStorage); the restored cookies are readable
//      through `context.cookies()` and through
//      `context.storageState()` on a context with no visited
//      origins. A `storageState()` read AFTER a navigation
//      needs localStorage + Fetch interception (out of scope
//      for M42 — see the F2 note at step 5).
//   6. `context.close()` shrinks `browser.contexts()` and
//      closes the context's pages.
//
// Fixture: `/set?c=X` sets `session=X; Path=/`;
// `/echo` returns the received `Cookie` header (or `(none)`);
// `/` is a blank document (a page needs a document before
// it can `fetch('/echo')`).
//
// Usage: node playwright-contexts.mjs
// Exit code 0 = the whole flow passed. The server is spawned
// here (debug `veyra devtools --port 0`) and killed by the
// script — `browser.close()` on a connectOverCDP browser
// only disconnects.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/set') {
    const c = url.searchParams.get('c') ?? '?';
    res.writeHead(200, {
      'content-type': 'text/html',
      'set-cookie': `session=${c}; Path=/`,
    });
    res.end(`<!doctype html><body>set ${c}</body>`);
  } else if (url.pathname === '/echo') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(req.headers.cookie ?? '(none)');
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><body>blank</body>');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr=${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

// Read the Cookie header the fixture sees, via a same-origin
// fetch from the page's own document.
const echo = (page) => page.evaluate(() => fetch('/echo').then((r) => r.text()));

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const defaultCtx = browser.contexts()[0] ?? (await browser.newContext());
  const pageD = await defaultCtx.newPage();
  const ctxA = await browser.newContext();
  const pageA = await ctxA.newPage();
  const ctxB = await browser.newContext();
  const pageB = await ctxB.newPage();

  await pageA.goto(`${fixtureUrl}/set?c=A`, { timeout: 10_000 });
  await pageB.goto(`${fixtureUrl}/set?c=B`, { timeout: 10_000 });
  await pageD.goto(`${fixtureUrl}/`, { timeout: 10_000 });

  // 1. Navigation sends only the context's own cookie.
  const echoA = await echo(pageA);
  const echoB = await echo(pageB);
  const echoD = await echo(pageD);
  if (echoA !== 'session=A' || echoB !== 'session=B' || echoD !== '(none)') {
    fail('echo', `expected A='session=A' B='session=B' D='(none)', got A=${echoA} B=${echoB} D=${echoD}`);
  }
  console.error('[playwright-contexts] echo isolation OK: A=session=A B=session=B D=(none)');

  // 2. context.cookies() is per context.
  const cookiesA = await ctxA.cookies();
  const cookiesB = await ctxB.cookies();
  const cookiesD = await defaultCtx.cookies();
  const names = (cs) => cs.map((c) => `${c.name}=${c.value}`).sort().join(';');
  if (names(cookiesA) !== 'session=A' || names(cookiesB) !== 'session=B' || cookiesD.length !== 0) {
    fail('cookies', `expected A=[session=A] B=[session=B] D=[], got A=[${names(cookiesA)}] B=[${names(cookiesB)}] D=[${names(cookiesD)}]`);
  }
  console.error('[playwright-contexts] cookies() isolation OK');

  // 3. addCookies in A is visible in A only.
  await ctxA.addCookies([{ name: 'seed', value: 'x', url: `${fixtureUrl}/` }]);
  const cookiesA2 = await ctxA.cookies();
  const cookiesB2 = await ctxB.cookies();
  if (names(cookiesA2) !== 'seed=x;session=A' || names(cookiesB2) !== 'session=B') {
    fail('addCookies', `expected A=[seed=x;session=A] B=[session=B], got A=[${names(cookiesA2)}] B=[${names(cookiesB2)}]`);
  }
  const echoA2 = await echo(pageA);
  const echoB2 = await echo(pageB);
  if (!echoA2.includes('session=A') || !echoA2.includes('seed=x') || echoB2 !== 'session=B') {
    fail('addCookies-echo', `expected A to contain session=A+seed=x and B='session=B', got A=${echoA2} B=${echoB2}`);
  }
  console.error('[playwright-contexts] addCookies isolation OK');

  // 4. clearCookies in A empties A; B is intact.
  await ctxA.clearCookies();
  const cookiesA3 = await ctxA.cookies();
  const cookiesB3 = await ctxB.cookies();
  if (cookiesA3.length !== 0 || names(cookiesB3) !== 'session=B') {
    fail('clearCookies', `expected A=[] B=[session=B], got A=[${names(cookiesA3)}] B=[${names(cookiesB3)}]`);
  }
  const echoA3 = await echo(pageA);
  const echoB3 = await echo(pageB);
  if (echoA3 !== '(none)' || echoB3 !== 'session=B') {
    fail('clearCookies-echo', `expected A='(none)' B='session=B', got A=${echoA3} B=${echoB3}`);
  }
  console.error('[playwright-contexts] clearCookies isolation OK');

  // 5. storageState with cookies only (no origins).
  // NOTE (M42 finding F2): a `storageState()` READ on a
  // context that has VISITED origins goes through
  // `visitOrigins` — a storage-state page + a request
  // interceptor (`Network.setCacheDisabled` + `Fetch.enable`)
  // + the StorageScript collect, which reads
  // `window.localStorage` unguarded. Veyra has no
  // localStorage and no Fetch interception (both out of
  // scope for M42), so that read cannot succeed yet; it is
  // a documented gap, not a gate step. What IS proven here:
  // the cookies-only restore works, the restored cookies
  // are readable through `context.cookies()`, and the
  // `storageState()` read works on a context with no
  // visited origins (returns `{cookies, origins: []}`).
  const storageState = {
    cookies: [{ name: 'ss', value: '1', domain: '127.0.0.1', path: '/' }],
  };
  const ctxSS = await browser.newContext({ storageState });
  const pageSS = await ctxSS.newPage();
  await pageSS.goto(`${fixtureUrl}/`, { timeout: 10_000 });
  const echoSS = await echo(pageSS);
  if (echoSS !== 'ss=1') {
    fail('storageState', `expected restored cookie 'ss=1', got ${echoSS}`);
  }
  const cookiesSS = await ctxSS.cookies();
  if (names(cookiesSS) !== 'ss=1') {
    fail('storageState-cookies', `expected ctxSS.cookies()=[ss=1], got [${names(cookiesSS)}]`);
  }
  const ctxSS2 = await browser.newContext({ storageState });
  const state = await ctxSS2.storageState();
  const ss = (state.cookies ?? []).find((c) => c.name === 'ss');
  if (!ss || ss.value !== '1') {
    fail('storageState-read', `expected storageState to contain ss=1, got ${JSON.stringify(state)}`);
  }
  if ((state.origins ?? []).length !== 0) {
    fail('storageState-read', `expected origins [], got ${JSON.stringify(state.origins)}`);
  }
  console.error('[playwright-contexts] storageState (cookies only) OK');

  // 6. Closing B shrinks browser.contexts() and closes its pages.
  const before = browser.contexts().length;
  await ctxB.close();
  if (browser.contexts().length !== before - 1) {
    fail('close', `expected contexts ${before} -> ${before - 1}, got ${browser.contexts().length}`);
  }
  if (!pageB.isClosed()) {
    fail('close', 'pageB is not closed after ctxB.close()');
  }
  console.error('[playwright-contexts] context close OK');

  await browser.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
