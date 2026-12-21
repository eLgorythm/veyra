// Gate 3 (M42): the REAL puppeteer-core client against the
// REAL BiDi server — one cookie jar per user context.
// `browser.createBrowserContext()` -> newPage -> goto the
// local fixture that sets a cookie per context -> prove:
//   1. Each context's navigation sends ONLY its own cookie
//      (`/echo` returns the received `Cookie` header):
//      A reads `session=A`, B reads `session=B`, the default
//      context (never visited /set) reads `(none)`.
//   2. `browserContext.cookies()` (the `storageKey`
//      partition) shows only that context's cookies, and
//      `page.cookies()` (the `context` partition) agrees.
//   3. `browserContext.setCookie()` in A is visible in A
//      only (cookies + /echo); B is untouched.
//   4. `browserContext.setCookie()` with an `expires` persists
//      WITH the right expiry (M97, Puppeteer 25.18.1 #15805:
//      expiry is now sent as an integer; Veyra reads it with
//      `Value::as_u64`, so a float silently fell to a session
//      cookie under 25.16).
//   5. `browserContext.close()` shrinks
//      `browser.browserContexts()` and closes its pages.
//   6. `Target.close()` (Puppeteer 25.19.0 #15830) on pageB's
//      target closes the page (BiDi: `browsingContext.close`)
//      and shrinks `browser.targets()`.
//
// Strict: ANY step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary, which the Rust integration test
// (`puppeteer_contexts_flow`) parses and asserts on.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-contexts-bidi.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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

function fail(message) {
  throw new Error(message);
}

// Read the Cookie header the fixture sees, via a same-origin
// fetch from the page's own document.
const echo = (page) => page.evaluate(() => fetch('/echo').then((r) => r.text()));
const names = (cs) => cs.map((c) => `${c.name}=${c.value}`).sort().join(';');

async function main() {
  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });
  console.error(`[puppeteer-contexts] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const pageD = await browser.newPage();
    const ctxA = await browser.createBrowserContext();
    const pageA = await ctxA.newPage();
    const ctxB = await browser.createBrowserContext();
    const pageB = await ctxB.newPage();

    await pageA.goto(`${fixtureUrl}/set?c=A`, { timeout: 10000, waitUntil: 'domcontentloaded' });
    await pageB.goto(`${fixtureUrl}/set?c=B`, { timeout: 10000, waitUntil: 'domcontentloaded' });
    await pageD.goto(`${fixtureUrl}/`, { timeout: 10000, waitUntil: 'domcontentloaded' });

    // 1. Navigation sends only the context's own cookie.
    const echoA = await echo(pageA);
    const echoB = await echo(pageB);
    const echoD = await echo(pageD);
    if (echoA !== 'session=A' || echoB !== 'session=B' || echoD !== '(none)') {
      fail(`echo: expected A='session=A' B='session=B' D='(none)', got A=${echoA} B=${echoB} D=${echoD}`);
    }
    console.error('[puppeteer-contexts] echo isolation OK: A=session=A B=session=B D=(none)');

    // 2. browserContext.cookies() is per context; page.cookies()
    // (the `context` partition) agrees with it.
    const cookiesA = await ctxA.cookies();
    const cookiesB = await ctxB.cookies();
    const cookiesD = await browser.defaultBrowserContext().cookies();
    if (names(cookiesA) !== 'session=A' || names(cookiesB) !== 'session=B' || cookiesD.length !== 0) {
      fail(`cookies: expected A=[session=A] B=[session=B] D=[], got A=[${names(cookiesA)}] B=[${names(cookiesB)}] D=[${names(cookiesD)}]`);
    }
    const pageCookiesA = await pageA.cookies();
    if (names(pageCookiesA) !== 'session=A') {
      fail(`page.cookies: expected A=[session=A], got [${names(pageCookiesA)}]`);
    }
    console.error('[puppeteer-contexts] cookies() isolation OK (context + page agree)');

    // 3. setCookie in A is visible in A only.
    await ctxA.setCookie({ name: 'seed', value: 'x', url: `${fixtureUrl}/` });
    const cookiesA2 = await ctxA.cookies();
    const cookiesB2 = await ctxB.cookies();
    if (names(cookiesA2) !== 'seed=x;session=A' || names(cookiesB2) !== 'session=B') {
      fail(`setCookie: expected A=[seed=x;session=A] B=[session=B], got A=[${names(cookiesA2)}] B=[${names(cookiesB2)}]`);
    }
    const echoA2 = await echo(pageA);
    const echoB2 = await echo(pageB);
    if (!echoA2.includes('session=A') || !echoA2.includes('seed=x') || echoB2 !== 'session=B') {
      fail(`setCookie-echo: expected A to contain session=A+seed=x and B='session=B', got A=${echoA2} B=${echoB2}`);
    }
    console.error('[puppeteer-contexts] setCookie isolation OK');

    // 4. setCookie with an expiry persists WITH the right
    // expiry — not merely as a session cookie. The caller
    // passes a float (`Date.now() / 1000 + 3600`); 25.18.1
    // floors it to an integer on the wire, which is exactly
    // what Veyra's `Value::as_u64` read needs (a float fell
    // through to `None` → session cookie under 25.16, and
    // `cookies()` would report `expires: -1`).
    const wantExpiry = Date.now() / 1000 + 3600;
    await ctxA.setCookie({ name: 'timed', value: 'y', url: `${fixtureUrl}/`, expires: wantExpiry });
    const cookiesA3 = await ctxA.cookies();
    const timed = cookiesA3.find((c) => c.name === 'timed');
    if (!timed || typeof timed.expires !== 'number' || Math.abs(timed.expires - wantExpiry) > 3) {
      fail(`setCookie-expiry: expected timed expires ≈ ${wantExpiry}, got ${JSON.stringify(timed)}`);
    }
    const pageTimed = (await pageA.cookies()).find((c) => c.name === 'timed');
    if (!pageTimed || pageTimed.expires !== timed.expires) {
      fail(`setCookie-expiry: page.cookies disagrees, got ${JSON.stringify(pageTimed)}`);
    }
    console.error('[puppeteer-contexts] setCookie expiry persists OK');

    // 5. Closing A shrinks browser.browserContexts() and
    // closes its pages.
    const before = browser.browserContexts().length;
    await ctxA.close();
    if (browser.browserContexts().length !== before - 1) {
      fail(`close: expected contexts ${before} -> ${before - 1}, got ${browser.browserContexts().length}`);
    }
    if (!pageA.isClosed()) {
      fail('close: pageA is not closed after ctxA.close()');
    }
    console.error('[puppeteer-contexts] context close OK');

    // 6. `Target.close()` (Puppeteer 25.19.0 #15830) — on the
    // BiDi path a page target's close() is `page.close()` →
    // `browsingContext.close` (bidi/Target.js:76,
    // bidi/Page.js:314, bidi/core/BrowsingContext.js:342);
    // the CDP side sends `Target.closeTarget`
    // (cdp/Target.js:165 → cdp/Browser.js:156). Close pageB
    // through its target and prove the page is gone and the
    // target list shrinks. The removal is event-driven
    // (`contextDestroyed` arrives after the close response),
    // so poll instead of asserting immediately.
    const targetsBefore = browser.targets();
    const targetB = targetsBefore.find((t) => t.url() === `${fixtureUrl}/set?c=B`);
    if (!targetB) {
      fail(`target.close: no page target for ${fixtureUrl}/set?c=B in [${targetsBefore.map((t) => `${t.type()}:${t.url()}`).join(', ')}]`);
    }
    await targetB.close();
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      if (pageB.isClosed() && browser.targets().length === targetsBefore.length - 1) break;
      await new Promise((r) => setTimeout(r, 50));
    }
    if (!pageB.isClosed()) {
      fail('target.close: pageB is not closed after target.close()');
    }
    if (browser.targets().length !== targetsBefore.length - 1) {
      fail(`target.close: expected targets ${targetsBefore.length} -> ${targetsBefore.length - 1}, got ${browser.targets().length}`);
    }
    console.error('[puppeteer-contexts] Target.close() OK');

    console.log(JSON.stringify({ ok: true }));
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // The server may already be gone (browser.close shuts
        // it down); the child kill below covers the rest.
      }
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[puppeteer-contexts] FAILED: ${err.message}`);
  process.exit(1);
});
