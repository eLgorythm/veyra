// Gate 1 (M50): Playwright over CDP — request interception (Fetch domain).
// Local fixture server + `context.route()`:
//   1. route continue with a modified header (the server sees it);
//   2. route fulfill custom status/headers/body (the server is NEVER
//      hit for that URL — the hit counter proves it);
//   3. route abort (requestfailed with net::ERR_ABORTED, page keeps loading);
//   4. non-matching URL loads normally (route handler never fires);
//   5. data: URL never pauses (handler sees no data: URL);
//   6. interception disabled (unrouteAll) -> requests flow, handler silent;
//   7. route on the DOCUMENT request (fulfill <html>);
//   8. THE HEADLINE (M51 update of the M50 correction): `browser.newContext({
//      storageState })` now SUCCEEDS — M51 built IndexedDB, so the
//      IndexedDB throw M50 pinned here is gone by design. This step
//      asserts the restore works (localStorage sa/sb present in the
//      fresh context), the same shape as M51 Gate 1 step 7.
//
// Usage: VEYRA_BIN=/path/to/veyra node playwright-intercept.mjs
// (default binary is target/debug/veyra, like the other gate scripts;
// the M50 gates run it with VEYRA_BIN=target/release/veyra.)
// Exit 0 = all assertions passed. Note: Playwright's `browser.close()`
// on a connectOverCDP browser only disconnects — it does NOT shut the
// server down; the script kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin =
  process.env.VEYRA_BIN ||
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const PNG_1X1_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

const hits = new Map();
const count = (path) => hits.get(path) || 0;

const fixture = http.createServer((req, res) => {
  const path = req.url.split('?')[0];
  hits.set(path, (hits.get(path) || 0) + 1);
  if (path === '/echo-headers') {
    // Echo the request headers back as JS (the route's header
    // override must be visible here).
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(`window.__echo = ${JSON.stringify(req.headers)};`);
    return;
  }
  if (path === '/fulfill-me' || path === '/abort-me') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end('window.__realServed = true;');
    return;
  }
  if (path === '/plain.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end('window.__plain = true;');
    return;
  }
  if (path === '/page-echo') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/echo-headers"></script></body></html>');
    return;
  }
  if (path === '/page-fulfill') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/fulfill-me"></script></body></html>');
    return;
  }
  if (path === '/page-abort') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/abort-me"></script></body></html>');
    return;
  }
  if (path === '/page-nomatch') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/plain.js"></script></body></html>');
    return;
  }
  if (path === '/page-data') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(
      `<html><body><img id="di" src="data:image/png;base64,${PNG_1X1_BASE64}"><script src="/plain.js"></script></body></html>`,
    );
    return;
  }
  if (path === '/page-plain') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body>plain</body></html>');
    return;
  }
  if (path === '/doc') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><h1 id="t">real-doc</h1></body></html>');
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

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
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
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

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-intercept] ${step} OK`);
};

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  // 1. Route continue with a modified header: the server sees it.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await ctx.route('**/echo-headers', async (route) => {
      const headers = { ...route.request().headers(), 'x-intercepted': 'yes' };
      await route.continue({ headers });
    });
    await page.goto(`${origin}/page-echo`);
    eq(
      await page.evaluate(() => window.__echo && window.__echo['x-intercepted']),
      'yes',
      '1 modified header reaches the server',
    );
    eq(
      typeof (await page.evaluate(() => window.__echo && window.__echo['user-agent'])),
      'string',
      '1 default user-agent still sent',
    );
    await ctx.close();
  }

  // 2. Route fulfill: custom status/headers/body, server never hit.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const statuses = [];
    page.on('response', (r) => {
      if (r.url().endsWith('/fulfill-me')) statuses.push(r.status());
    });
    await ctx.route('**/fulfill-me', async (route) => {
      await route.fulfill({
        status: 201,
        headers: { 'content-type': 'text/javascript', 'x-fulfilled': '1' },
        body: 'window.__fulfilled = 201;',
      });
    });
    await page.goto(`${origin}/page-fulfill`);
    eq(await page.evaluate(() => window.__fulfilled), 201, '2 fulfilled body runs');
    eq(count('/fulfill-me'), 0, '2 server never hit for fulfilled URL');
    eq(JSON.stringify(statuses), '[201]', '2 response status is the fulfilled 201');
    await ctx.close();
  }

  // 3. Route abort: requestfailed with net::ERR_ABORTED, page keeps loading.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const failed = [];
    page.on('requestfailed', (r) => {
      failed.push(`${r.url()} :: ${r.failure()?.errorText}`);
    });
    await ctx.route('**/abort-me', async (route) => {
      await route.abort('aborted');
    });
    await page.goto(`${origin}/page-abort`);
    eq(failed.length, 1, '3 exactly one requestfailed');
    if (!failed[0].includes('ERR_ABORTED')) {
      fail('3 abort error text', `expected ERR_ABORTED, got ${JSON.stringify(failed)}`);
    }
    console.error('[playwright-intercept] 3 abort error text OK');
    eq(count('/abort-me'), 0, '3 server never hit for aborted URL');
    eq(await page.evaluate(() => 1 + 1), 2, '3 page keeps loading after abort');
    await ctx.close();
  }

  // 4. Non-matching URL loads normally; the route handler never fires.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    let fired = 0;
    await ctx.route('**/nomatch-*', async (route) => {
      fired += 1;
      await route.continue();
    });
    await page.goto(`${origin}/page-nomatch`);
    eq(await page.evaluate(() => window.__plain), true, '4 non-matching resource loads');
    eq(fired, 0, '4 route handler never fires');
    await ctx.close();
  }

  // 5. data: URL never pauses: the catch-all handler sees no data: URL,
  // and the data: image still renders.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const seen = [];
    await ctx.route('**/*', async (route) => {
      seen.push(route.request().url());
      await route.continue();
    });
    await page.goto(`${origin}/page-data`);
    if (seen.some((u) => u.startsWith('data:'))) {
      fail('5 data: pause', `handler saw data: URLs: ${JSON.stringify(seen)}`);
    }
    console.error('[playwright-intercept] 5 no data: URL paused OK');
    if (!seen.some((u) => u.endsWith('/plain.js'))) {
      fail('5 handler active', `handler never fired for http(s): ${JSON.stringify(seen)}`);
    }
    console.error('[playwright-intercept] 5 handler active for http(s) OK');
    // Veyra binds no `HTMLImageElement.complete` / `naturalWidth`
    // / `.src` (pre-existing gaps, not M50's) — the decode itself
    // is proven at the loader level (`fetch_many` data: tests).
    // The gate asserts the element + data: src survive the load
    // intact, via the bound `getAttribute`.
    eq(
      await page.evaluate(() => {
        const img = document.getElementById('di');
        const src = img === null ? null : img.getAttribute('src');
        return src !== null && src.startsWith('data:image/png;base64,');
      }),
      true,
      '5 data: image element intact with data: src',
    );
    await ctx.close();
  }

  // 6. Interception disabled (unrouteAll): requests flow, handler silent.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    let fired = 0;
    await ctx.route('**/*', async (route) => {
      fired += 1;
      await route.continue();
    });
    await page.goto(`${origin}/page-plain`);
    if (fired === 0) fail('6 handler setup', 'handler never fired while enabled');
    console.error('[playwright-intercept] 6 handler fires while enabled OK');
    await ctx.unrouteAll({ behavior: 'wait' });
    fired = 0;
    await page.goto(`${origin}/page-plain`);
    eq(fired, 0, '6 handler silent after unrouteAll');
    eq(await page.evaluate(() => document.body.textContent), 'plain', '6 page loads after disable');
    await ctx.close();
  }

  // 7. Route on the DOCUMENT request: fulfill <html>, server never hit.
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await ctx.route('**/doc', async (route) => {
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'text/html' },
        body: '<html><body><h1 id="t">fulfilled-doc</h1></body></html>',
      });
    });
    await page.goto(`${origin}/doc`);
    eq(
      await page.evaluate(() => document.getElementById('t').textContent),
      'fulfilled-doc',
      '7 fulfilled document renders',
    );
    eq(count('/doc'), 0, '7 server never hit for fulfilled document');
    await ctx.close();
  }

  // 8. THE HEADLINE (M51 update): storageState restore now SUCCEEDS.
  // M50 pinned the IndexedDB throw here ("Full restore is M51's
  // headline"); M51 built IndexedDB, so the throw is gone by design
  // and this step now asserts the restore works — the same shape as
  // M51 Gate 1 step 7 (localStorage-only state restores sa/sb).
  {
    const ctxA = await browser.newContext();
    const pageA = await ctxA.newPage();
    await pageA.goto(`${origin}/page-plain`);
    await pageA.evaluate(() => {
      localStorage.setItem('sa', '1');
      localStorage.setItem('sb', '2');
    });
    const state = await ctxA.storageState();
    await ctxA.close();
    const ctxB = await browser.newContext({ storageState: state });
    const pageB = await ctxB.newPage();
    await pageB.goto(`${origin}/page-plain`);
    eq(
      await pageB.evaluate(() => localStorage.getItem('sa')),
      '1',
      '8 restored sa',
    );
    eq(
      await pageB.evaluate(() => localStorage.getItem('sb')),
      '2',
      '8 restored sb',
    );
    console.error('[playwright-intercept] 8 restore succeeds, sa/sb restored OK');
    await ctxB.close();
  }

  console.error('[playwright-intercept] {"ok":true}');
} catch (e) {
  fail('top', e && e.stack ? e.stack : String(e));
} finally {
  if (browser) await browser.close().catch(() => {});
  server.kill('SIGTERM');
  fixture.close();
}
