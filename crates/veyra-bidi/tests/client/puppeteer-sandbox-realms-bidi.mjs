// Gate 1 (M111): Puppeteer over BiDi + a raw-WS BiDi client on the
// same server — runtime-per-sandbox: each sandbox realm gets its
// OWN Boa global, while the DOM stays shared.
//
// Puppeteer drives the page (goto, main-realm evaluates,
// `waitForSelector` for assertion 7); the raw client expresses
// what Puppeteer cannot — NAMED sandboxes ("iso", "iso2", "exp"),
// `script.createRealm`, `getRealms`, `locateNodes`, and a
// cross-realm handle passed as `this`.
//
// Assertions (7):
//   (1) Global isolation, both directions: sandbox "iso" sets
//       `window.__iso = 1`; the main realm reads it as
//       `undefined`; the sandbox reads `window.__main` (set in
//       the main realm) as `undefined`. Sub-check: Puppeteer's
//       own `frame.isolatedRealm()` is a real sandbox too — a
//       global set there is `undefined` in the main realm.
//   (2) Two sandboxes are separate: "iso" and "iso2" do not see
//       each other's globals.
//   (3) Shared DOM: `document.title` reads the same in both
//       realms; a sandbox `document.title = "from-sandbox"` is
//       visible from the main realm; a node located in the main
//       realm resolves to the SAME `sharedId` from the sandbox.
//   (4) `script.createRealm` explicit path: create sandbox
//       "exp", evaluate in it, isolation holds (same probes as
//       (1), one each way).
//   (5) Cross-realm handle honesty: an element handle obtained
//       in the main realm passed as `this` (and as an argument)
//       to a sandbox `callFunction` → `no such handle` — not a
//       wrong object, not a crash.
//   (6) `awaitPromise` in a sandbox: a promise resolving via
//       `setTimeout(..., 50)` with `awaitPromise: true`
//       returns the value (not the M105 fast error, not a hang).
//       Elapsed time is MEASURED in the log, not gated on a
//       lower bound (the timer clock can resolve a 50 ms timer
//       early when the last idle tick is stale — named
//       follow-up, see the eval doc §6).
//   (7) Navigation freshness: after a second navigation the
//       sandbox global is fresh (`window.__iso` is `undefined`
//       again) and the realm id has ROTATED (M204 A200-M18:
//       `getRealms` lists a fresh `realm-<tab>-<n>`); the M107
//       second-navigation `waitForSelector` flow still passes.
//
// The first-use tax (M107 §7.5: the first evaluate in a fresh
// sandbox realm pays a Boa `Context` + `install_globals`
// construction) is MEASURED in the log, not gated.
//
// The server is spawned here (debug `veyra bidi --port 0`) and
// killed in `finally`.
//
// Usage: node puppeteer-sandbox-realms-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Sandbox Fixture</title></head>' +
  '<body style="margin:0"><div id="x">x</div></body></html>';
const fixtureHtml2 =
  '<!doctype html><html><head><title>Veyra Sandbox Fixture 2</title></head>' +
  '<body style="margin:0"><div id="x">x2</div></body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/page2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml2);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;
const page2Url = `http://127.0.0.1:${port}/page2`;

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
  console.error(`[puppeteer-sandbox-realms-bidi] server at ${wsUrl}`);

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 30_000 });

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-sandbox-realms-bidi] ${step} OK`);
    };

    // --- Raw-WS BiDi client on the same server (named sandboxes). ---
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    ws.onmessage = (msg) => {
      let value;
      try {
        value = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (value.type === 'event') {
        events.push(value);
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
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10_000);
        pending.set(id, (reply) => {
          clearTimeout(timer);
          resolve(reply);
        });
        ws.send(JSON.stringify({ id, method, params }));
      });
    };
    const ok = (reply, method) => {
      if (reply.type !== 'success') {
        fail(method, `failed: ${JSON.stringify(reply)}`);
      }
      return reply.result;
    };
    const expectError = (reply, method, error) => {
      if (reply.type !== 'error' || reply.error !== error) {
        fail(method, `expected error ${JSON.stringify(error)}, got ${JSON.stringify(reply)}`);
      }
    };
    // Broadcast events drain AFTER the command reply (M107
    // lesson) — poll for them instead of sleeping.
    const waitForEvents = async (predicate, what) => {
      const deadline = Date.now() + 5000;
      for (;;) {
        if (predicate(events)) return;
        if (Date.now() > deadline) {
          fail(what, `did not arrive; got: ${JSON.stringify(events.map((e) => e.method))}`);
        }
        await sleep(25);
      }
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    ok(await call('session.subscribe', { events: ['script'] }), 'session.subscribe');
    // The tab Puppeteer navigated: the only context whose URL
    // is the fixture page.
    const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
    const ctxEntry = (tree.contexts ?? []).find((c) => c.url === pageUrl);
    if (!ctxEntry) {
      fail('find context', `no context with url ${pageUrl} in ${JSON.stringify(tree)}`);
    }
    const context = ctxEntry.context;
    console.error(`[puppeteer-sandbox-realms-bidi] raw client on context ${context}`);

    const rawEval = async (expression, target, extra = {}) => {
      const r = await call('script.evaluate', { expression, target, ...extra });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const rawEvalValue = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result;
    };
    const isUndefined = (remote) => remote?.type === 'undefined';
    const numValue = (remote) => {
      if (remote?.type !== 'number') fail('number result', JSON.stringify(remote));
      return remote.value;
    };
    const strValue = (remote) => {
      if (remote?.type !== 'string') fail('string result', JSON.stringify(remote));
      return remote.value;
    };

    // (1) Global isolation, both directions.
    await rawEval('window.__main = 1', { context });
    const t0 = Date.now();
    await rawEval('window.__iso = 1', { context, sandbox: 'iso' });
    const firstUseMs = Date.now() - t0;
    console.error(`[puppeteer-sandbox-realms-bidi] first sandbox evaluate: ${firstUseMs} ms (M107 §7.5 tax, measured not gated)`);
    await waitForEvents(
      () => events.some((e) => e.method === 'script.realmCreated' && e.params?.sandbox === 'iso'),
      'realmCreated for learned iso',
    );
    eq(isUndefined(await rawEvalValue('window.__iso', { context })), true, '(1) main sees no __iso');
    eq(isUndefined(await rawEvalValue('window.__main', { context, sandbox: 'iso' })), true, '(1) iso sees no __main');
    eq(numValue(await rawEvalValue('window.__iso', { context, sandbox: 'iso' })), 1, '(1) iso sees its own __iso');
    // Puppeteer's own isolated realm is a real sandbox too.
    const frame = page.mainFrame();
    const isoRealm = frame.isolatedRealm();
    eq(await isoRealm.evaluate(() => { window.__pup = 9; return window.__pup; }), 9, '(1) isolatedRealm sets its global');
    eq(await page.evaluate(() => window.__pup), undefined, '(1) main sees no __pup');

    // (2) Two sandboxes are separate.
    await rawEval('window.__iso2 = 1', { context, sandbox: 'iso2' });
    eq(isUndefined(await rawEvalValue('window.__iso2', { context, sandbox: 'iso' })), true, '(2) iso sees no __iso2');
    eq(isUndefined(await rawEvalValue('window.__iso', { context, sandbox: 'iso2' })), true, '(2) iso2 sees no __iso');
    eq(numValue(await rawEvalValue('window.__iso2', { context, sandbox: 'iso2' })), 1, '(2) iso2 sees its own __iso2');

    // (3) Shared DOM.
    eq(strValue(await rawEvalValue('document.title', { context })), 'Veyra Sandbox Fixture', '(3) main title');
    eq(strValue(await rawEvalValue('document.title', { context, sandbox: 'iso' })), 'Veyra Sandbox Fixture', '(3) iso title same');
    await rawEval('document.title = "from-sandbox"', { context, sandbox: 'iso' });
    eq(strValue(await rawEvalValue('document.title', { context })), 'from-sandbox', '(3) main sees sandbox title mutation');
    eq(await page.evaluate(() => document.title), 'from-sandbox', '(3) Puppeteer sees sandbox title mutation');
    const located = ok(
      await call('browsingContext.locateNodes', {
        context,
        locator: { type: 'css', value: { value: '#x' } },
      }),
      'browsingContext.locateNodes',
    );
    const mainSharedId = located.nodes?.[0]?.sharedId;
    if (typeof mainSharedId !== 'string') {
      fail('(3) locateNodes', `no sharedId in ${JSON.stringify(located)}`);
    }
    const sandboxNode = await rawEvalValue("document.querySelector('#x')", { context, sandbox: 'iso' }, { resultOwnership: 'root' });
    if (sandboxNode?.type !== 'node' || sandboxNode?.sharedId !== mainSharedId) {
      fail('(3) sandbox node sharedId', `expected ${mainSharedId}, got ${JSON.stringify(sandboxNode)}`);
    }
    console.error('[puppeteer-sandbox-realms-bidi] (3) sandbox node resolves to the same sharedId OK');

    // (4) createRealm explicit path.
    const exp = ok(
      await call('script.createRealm', { type: 'window', context, sandbox: 'exp' }),
      'script.createRealm (exp)',
    );
    if (typeof exp.realm !== 'string' || !/^realm-\d+-\d+$/.test(exp.realm)) {
      fail('(4) createRealm', `unexpected realm id ${JSON.stringify(exp.realm)}`);
    }
    await rawEval('window.__exp = 1', { context, sandbox: 'exp' });
    eq(isUndefined(await rawEvalValue('window.__exp', { context })), true, '(4) main sees no __exp');
    eq(isUndefined(await rawEvalValue('window.__main', { context, sandbox: 'exp' })), true, '(4) exp sees no __main');
    eq(numValue(await rawEvalValue('window.__exp', { context, sandbox: 'exp' })), 1, '(4) exp sees its own __exp');

    // (5) Cross-realm handle honesty.
    const mainNode = await rawEvalValue("document.querySelector('#x')", { context }, { resultOwnership: 'root' });
    if (mainNode?.type !== 'node' || typeof mainNode?.handle !== 'string') {
      fail('(5) main node handle', `expected a node with handle, got ${JSON.stringify(mainNode)}`);
    }
    const handle = mainNode.handle;
    expectError(
      await call('script.callFunction', {
        functionDeclaration: 'function() { return 1; }',
        target: { context, sandbox: 'iso' },
        this: { handle },
      }),
      'script.callFunction cross-realm this',
      'no such handle',
    );
    console.error('[puppeteer-sandbox-realms-bidi] (5) cross-realm this → no such handle OK');
    expectError(
      await call('script.callFunction', {
        functionDeclaration: 'function(x) { return 1; }',
        target: { context, sandbox: 'iso' },
        arguments: [{ handle }],
      }),
      'script.callFunction cross-realm argument',
      'no such handle',
    );
    console.error('[puppeteer-sandbox-realms-bidi] (5) cross-realm argument → no such handle OK');

    // (6) awaitPromise in a sandbox: the promise resolves to
    // the value (not the M105 fast error, not a hang). The
    // elapsed time is MEASURED in the log, not gated on a
    // lower bound: `setTimeout` deadlines are computed from
    // `HostState.now`, which only `tick()` refreshes, and a
    // blocking command starves ticks — so a 50 ms timer can
    // legitimately resolve early when the last idle tick ran
    // more than the delay ago (proven: 3 ms after a 45 ms
    // blocking command; the main realm does the same). The
    // timer clock is a named follow-up (see the eval doc §6),
    // not an M111 gate: the plan's acceptance here is the
    // value, not the wait.
    const t1 = Date.now();
    const awaited = await rawEvalValue(
      'new Promise((resolve) => setTimeout(() => resolve(7), 50))',
      { context, sandbox: 'iso' },
      { awaitPromise: true },
    );
    const awaitMs = Date.now() - t1;
    eq(numValue(awaited), 7, '(6) sandbox awaitPromise returns 7');
    if (awaitMs >= 30_000) fail('(6) awaitPromise timing', `took ${awaitMs} ms — hung`);
    console.error(`[puppeteer-sandbox-realms-bidi] (6) sandbox awaitPromise returned in ${awaitMs} ms (measured, not gated) OK`);

    // (7) Navigation freshness + M107 waitForSelector flow.
    const realmsBefore = ok(await call('script.getRealms', { context }), 'script.getRealms (before nav)').realms;
    const isoBefore = realmsBefore.find((r) => r.sandbox === 'iso');
    if (!isoBefore) fail('(7) getRealms before', `no iso realm in ${JSON.stringify(realmsBefore)}`);
    await page.goto(page2Url, { timeout: 30_000 });
    await page.waitForSelector('#x', { timeout: 30_000 });
    console.error('[puppeteer-sandbox-realms-bidi] (7) M107 waitForSelector after second nav OK');
    const realmsAfter = ok(await call('script.getRealms', { context }), 'script.getRealms (after nav)').realms;
    const isoAfter = realmsAfter.find((r) => r.sandbox === 'iso');
    if (!isoAfter || isoAfter.realm === isoBefore.realm) {
      fail('(7) realm id did not rotate', `before ${isoBefore?.realm}, after ${JSON.stringify(isoAfter)}`);
    }
    console.error(`[puppeteer-sandbox-realms-bidi] (7) iso realm id rotated (${isoBefore.realm} -> ${isoAfter.realm}) OK`);
    eq(isUndefined(await rawEvalValue('window.__iso', { context, sandbox: 'iso' })), true, '(7) sandbox global fresh after nav');
    eq(isUndefined(await rawEvalValue('window.__main', { context })), true, '(7) main global fresh after nav');
    eq(strValue(await rawEvalValue('document.title', { context })), 'Veyra Sandbox Fixture 2', '(7) new document title');

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
    console.log(JSON.stringify({ ok: true, firstUseMs, awaitMs, isoRealm: isoAfter.realm }));
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[puppeteer-sandbox-realms-bidi] FAILED: ${err.message}`);
  try { server.kill('SIGKILL'); } catch { /* already dead */ }
  try { fixture.close(); } catch { /* already closed */ }
  code = 1;
}
process.exit(code);
