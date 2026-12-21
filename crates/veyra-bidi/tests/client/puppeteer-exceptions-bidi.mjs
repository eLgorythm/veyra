// Gate 1 (M96): Puppeteer over BiDi — exception surfacing.
// The same cases as Gate 1 (cdp-exceptions.mjs), driven over
// BiDi. The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture server (127.0.0.1, no live sites) serves a clean
// page, a page whose inline script throws at load, a page whose
// external script throws, and a page whose timer throws after
// writing a marker.
//
// Puppeteer half — `pageerror` (the client-visible surface of
// `log.entryAdded` type "javascript"): (a) bundle throw at load
// (1); (f, part 1) clean evaluate after it (1); (b) `page.evaluate`
// string throw (2) + function throw via `script.callFunction` (2);
// (c) timer throw (1); (e) no-throw control (1); (g)
// external-script throw (1); (f, part 2) dedup — every error
// exactly once (6).
// Raw half — a second WebSocket BiDi client on the same server
// asserts the wire shape directly: (r1) navigate throw carries
// type "javascript", level "error", text, source realm/context,
// integer timestamp (4); (r2) evaluate throw, same shape (3);
// (r3) clean evaluate adds no event (1); (d) addPreloadScript
// throwing at load, then removal (4) — raw only, because
// Puppeteer's evaluateOnNewDocument always sends `contexts`
// and Veyra honestly rejects that scoping (pre-existing).
// 27 assertions total.
//
// PLAN CORRECTION (see docs/EXCEPTION_SURFACING_EVALUATION.md
// §6): the plan says BiDi `type: "exception"`, but the BiDi spec
// has no such type — a log entry is "console" or "javascript"
// only, and Puppeteer 25.16 maps `type: "javascript"` to
// `pageerror` (`isJavaScriptLogEntry` is `type === 'javascript'`;
// any other type is only logged as "Unhandled LogEntry"). The
// events here are `type: "javascript"`; `pageerror` firing is
// itself proof of the type.
//
// Usage: node puppeteer-exceptions-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const cleanHtml =
  '<!doctype html><html><head><title>clean</title></head>' +
  '<body style="margin:0"><div id="t">ok</div></body></html>';
const bundleHtml =
  '<!doctype html><html><head><title>bundle</title></head>' +
  '<body style="margin:0"><div id="t">loaded</div>' +
  "<script>throw new Error('bundle-boom');</script>" +
  '</body></html>';
const extHtml =
  '<!doctype html><html><head><title>ext</title></head>' +
  '<body style="margin:0"><div id="t">loaded</div>' +
  '<script src="/ext.js"></script>' +
  '</body></html>';
const timerHtml =
  '<!doctype html><html><head><title>timer</title></head>' +
  '<body style="margin:0"><div id="t">ok</div>' +
  "<script>setTimeout(function () { document.getElementById('t').textContent = 'fired'; throw new Error('timer-boom'); }, 0);</script>" +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(cleanHtml);
  } else if (url.pathname === '/bundle') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(bundleHtml);
  } else if (url.pathname === '/ext') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(extHtml);
  } else if (url.pathname === '/ext.js') {
    res.writeHead(200, { 'content-type': 'application/javascript' });
    res.end("throw new Error('ext-boom');");
  } else if (url.pathname === '/timer') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(timerHtml);
  } else {
    res.writeHead(404);
    res.end();
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // `pageerror` is Puppeteer's surface for BiDi log.entryAdded
    // type "javascript" — it fires only for that type, so an
    // entry here proves the wire type.
    const pageErrors = [];
    page.on('pageerror', (e) => {
      pageErrors.push(e?.message ?? String(e));
    });
    const withMsg = (needle) => pageErrors.filter((m) => m.includes(needle));

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-exceptions-bidi] ${step} OK`);
    };
    const ok = (cond, step) => {
      if (!cond) fail(step, 'assertion failed');
      console.error(`[puppeteer-exceptions-bidi] ${step} OK`);
    };

    // (a) bundle-eval throw at load.
    await page.goto(`${fixtureUrl}bundle`, { timeout: 30_000 });
    await sleep(300);
    eq(withMsg('bundle-boom').length, 1, '(a) one pageerror for the bundle throw');

    // (f, part 1) a clean evaluate after the load-throw adds
    // nothing.
    await page.evaluate(() => 1 + 1);
    await sleep(300);
    eq(withMsg('bundle-boom').length, 1, '(f) bundle-boom still delivered exactly once');

    // (b) string evaluate throw: the evaluate rejects AND one
    // pageerror arrives. The rejection itself carries NO message
    // — pre-existing BiDi shape (BIDI_EVALUATION.md §8): the
    // result's exceptionDetails is `text: "Uncaught"` with
    // `exception: {"type": "error"}`, so Puppeteer builds an
    // empty-message Error. The real message arrives ONLY via
    // the pageerror — which is exactly what M96 adds.
    let rejected = await page
      .evaluate("throw new Error('eval-boom')")
      .then(
        () => false,
        () => true,
      );
    ok(rejected, '(b) string evaluate rejects');
    await sleep(300);
    eq(withMsg('eval-boom').length, 1, '(b) one pageerror for the evaluate throw');

    // (b2) function evaluate throw — Puppeteer sends this as
    // `script.callFunction`, the third actor site. Same
    // message-less rejection as (b).
    const rejectedFn = await page
      .evaluate(() => {
        throw new Error('call-boom');
      })
      .then(
        () => false,
        () => true,
      );
    ok(rejectedFn, '(b2) function evaluate rejects');
    await sleep(300);
    eq(withMsg('call-boom').length, 1, '(b2) one pageerror for the callFunction throw');

    // (c) timer throw — surfaces on a later command's drain.
    await page.goto(`${fixtureUrl}timer`, { timeout: 30_000 });
    await page.waitForFunction(
      () => document.getElementById('t').textContent === 'fired',
      { timeout: 10_000 },
    );
    await sleep(300);
    eq(withMsg('timer-boom').length, 1, '(c) one pageerror for the timer throw');

    // (e) no-throw control.
    const beforeClean = pageErrors.length;
    await page.goto(`${fixtureUrl}`, { timeout: 30_000 });
    await page.evaluate(() => 1 + 1);
    await sleep(300);
    eq(pageErrors.length - beforeClean, 0, '(e) no pageerrors for clean navigate + evaluate');

    // (g) external-script throw.
    await page.goto(`${fixtureUrl}ext`, { timeout: 30_000 });
    await sleep(300);
    eq(withMsg('ext-boom').length, 1, '(g) one pageerror for the external-script throw');

    // (f, part 2) dedup across the whole run: every error
    // exactly once.
    for (const needle of ['bundle-boom', 'eval-boom', 'call-boom', 'timer-boom', 'ext-boom']) {
      eq(withMsg(needle).length, 1, `(f) ${needle} delivered exactly once`);
    }
    eq(pageErrors.length, 5, '(f) five pageerrors in total');

  // ---- Raw half: the wire shape, on a second BiDi client. ----
  // Puppeteer proves the client-visible behavior; only the raw
  // event carries type / level / source / timestamp. It runs
  // BEFORE browser.close(): closing the browser shuts the
  // whole server down, so a raw connection after it cannot
  // even handshake.
  const ws = new WebSocket(wsUrl);
  const rawEvents = [];
  const pending = new Map();
  let nextId = 1;
  ws.onmessage = (msg) => {
    let value;
    try {
      value = JSON.parse(msg.data);
    } catch {
      return;
    }
    if (value.type === 'event') {
      rawEvents.push(value);
      return;
    }
    const entry = pending.get(value.id);
    if (entry) {
      pending.delete(value.id);
      entry(value);
    }
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('raw WebSocket connect failed'));
    setTimeout(() => reject(new Error('raw WebSocket open timeout 10s')), 10_000);
  });
  const call = (method, params = {}) => {
    const callId = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10_000);
      pending.set(callId, (reply) => {
        clearTimeout(timer);
        resolve(reply);
      });
      ws.send(JSON.stringify({ id: callId, method, params }));
    });
  };
  const expectSuccess = (reply, method) => {
    if (reply.type !== 'success') {
      throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  };
  const logEntries = (needle) =>
    rawEvents
      .filter((e) => e.method === 'log.entryAdded')
      .map((e) => e.params)
      .filter((p) => (p.text ?? '').includes(needle));
  const assertShape = (entry, needle, step) => {
    if (entry.type !== 'javascript') {
      throw new Error(`${step}: expected type "javascript", got ${JSON.stringify(entry.type)}`);
    }
    if (entry.level !== 'error') {
      throw new Error(`${step}: expected level "error", got ${JSON.stringify(entry.level)}`);
    }
    if (!(entry.text ?? '').includes(needle)) {
      throw new Error(`${step}: expected text to include ${needle}, got ${JSON.stringify(entry.text)}`);
    }
    if (typeof entry.timestamp !== 'number' || entry.timestamp <= 0) {
      throw new Error(`${step}: expected a positive integer timestamp, got ${JSON.stringify(entry.timestamp)}`);
    }
    if (typeof entry.source?.realm !== 'string' || typeof entry.source?.context !== 'string') {
      throw new Error(`${step}: expected source realm/context strings, got ${JSON.stringify(entry.source)}`);
    }
    console.error(`[puppeteer-exceptions-bidi] ${step} OK`);
  };

  expectSuccess(await call('session.status'), 'session.status');
  expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
  const created = expectSuccess(
    await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
    'browsingContext.create',
  );
  const context = created.context;
  expectSuccess(
    await call('session.subscribe', { events: ['log.entryAdded'] }),
    'session.subscribe',
  );

  // (r1) navigate throw, raw shape.
  expectSuccess(
    await call('browsingContext.navigate', { context, url: `${fixtureUrl}bundle`, wait: 'complete' }),
    'browsingContext.navigate',
  );
  await sleep(300);
  eq(logEntries('bundle-boom').length, 1, '(r1) one raw log.entryAdded for the bundle throw');
  const rawBundle = logEntries('bundle-boom')[0];
  assertShape(rawBundle, 'bundle-boom', '(r1) bundle entry shape');
  eq(rawBundle.source.context, context, '(r1) bundle entry source.context is the tab');
  // M204 A200-M18: realm ids rotate per navigation, so the
  // source realm is generation-suffixed after this navigate.
  if (!new RegExp(`^realm-${context}g\\d+$`).test(rawBundle.source.realm)) {
    fail(`(r1) bundle entry source.realm is realm-<tab>g<N>: got ${JSON.stringify(rawBundle.source.realm)}`);
  }
  console.error('[puppeteer-exceptions-bidi] (r1) bundle entry source.realm is realm-<tab>g<N> OK');

  // (r2) evaluate throw, raw shape.
  const evalReply = await call('script.evaluate', {
    expression: "throw new Error('raw-eval-boom')",
    target: { context },
    awaitPromise: false,
  });
  if (evalReply.type !== 'success' || !evalReply.result?.exceptionDetails) {
    throw new Error(`(r2) evaluate result carries exceptionDetails: ${JSON.stringify(evalReply)}`);
  }
  console.error('[puppeteer-exceptions-bidi] (r2) evaluate result carries exceptionDetails OK');
  await sleep(300);
  eq(logEntries('raw-eval-boom').length, 1, '(r2) one raw log.entryAdded for the evaluate throw');
  assertShape(logEntries('raw-eval-boom')[0], 'raw-eval-boom', '(r2) evaluate entry shape');

  // (r3) clean evaluate adds no event.
  const beforeRawClean = rawEvents.filter((e) => e.method === 'log.entryAdded').length;
  expectSuccess(
    await call('script.evaluate', { expression: '1+1', target: { context }, awaitPromise: false }),
    'script.evaluate clean',
  );
  await sleep(300);
  eq(
    rawEvents.filter((e) => e.method === 'log.entryAdded').length - beforeRawClean,
    0,
    '(r3) no raw event for a clean evaluate',
  );

  // (d) addPreloadScript throwing at load — RAW ONLY.
  // Puppeteer's `evaluateOnNewDocument` cannot drive this case:
  // it always sends `contexts: [contextId]`, and Veyra's
  // addPreloadScript honestly rejects any `contexts` scoping
  // ("preload scripts are global in Veyra") — pre-existing,
  // not M96. The raw call omits `contexts`, registers the
  // script globally, and the next load throws.
  const added = expectSuccess(
    await call('script.addPreloadScript', {
      functionDeclaration: "throw new Error('init-boom')",
    }),
    'script.addPreloadScript',
  );
  if (typeof added.script !== 'string') {
    throw new Error(`(d) addPreloadScript returned no script id: ${JSON.stringify(added)}`);
  }
  console.error('[puppeteer-exceptions-bidi] (d) addPreloadScript registers OK');
  expectSuccess(
    await call('browsingContext.navigate', { context, url: `${fixtureUrl}`, wait: 'complete' }),
    'browsingContext.navigate clean for (d)',
  );
  await sleep(300);
  eq(logEntries('init-boom').length, 1, '(d) one raw log.entryAdded for the preload-script throw');
  assertShape(logEntries('init-boom')[0], 'init-boom', '(d) preload entry shape');
  expectSuccess(
    await call('script.removePreloadScript', { script: added.script }),
    'script.removePreloadScript',
  );
  const beforeRemoveNav = logEntries('init-boom').length;
  expectSuccess(
    await call('browsingContext.navigate', { context, url: `${fixtureUrl}`, wait: 'complete' }),
    'browsingContext.navigate after removal',
  );
  await sleep(300);
  eq(logEntries('init-boom').length - beforeRemoveNav, 0, '(d) no event after the preload script is removed');

  ws.close();
  } finally {
    await browser.close();
  }
  console.error('[puppeteer-exceptions-bidi] ALL OK (27 assertions)');
} catch (e) {
  console.error(`FAIL: ${e?.stack ?? e}\nserver stderr: ${serverErr}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
