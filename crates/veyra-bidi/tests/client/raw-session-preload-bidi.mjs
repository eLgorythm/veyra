// Gate 1 (M117): raw-WS BiDi — session-scoped preload storage
// (owner-tag + prune on session end), proven without a Puppeteer
// client (Puppeteer cannot open a second session on the same
// server, so two sessions are driven explicitly over raw WS).
//
// Assertions (6):
//   (1) (prune-on-end) Session A adds a preload script (title
//       write); A ends (`session.end` + connection close);
//       session B navigates a fresh tab → title untouched.
//   (2) (prune-on-close) Session C adds a preload script, then
//       disconnects WITHOUT `session.end`; B navigates a fresh
//       tab → title untouched (the connection-close prune site).
//   (3) (cross-remove) Session B calls `removePreloadScript` on
//       A's script id (while A is alive) → `no such script`
//       (same error as an unknown id — the two are
//       indistinguishable by design, so B cannot probe A's
//       scripts).
//   (4) (own-remove) Session A removes its own script → success;
//       navigate → the script does not run.
//   (5) (cdp-untouched) A CDP script (added via
//       `Page.addScriptToEvaluateOnNewDocument`) still runs on a
//       CDP-driven tab after A ends AND after B ends (the shared
//       `AddInitScript` path with owner=Global still works).
//   (6) (order-kept) M115 order still holds: two scripts from
//       the same session run in registration order (title "ab").
//
// INFO (not gated): while A is still alive, A's script DOES run
// on B's tab — that is the recorded M117 §4 deviation
// (`run_scripts` carries no session id), not a gate failure.
// The observed value is printed, not asserted, so a future
// option-(b) implementation is not locked out by this gate.
//
// Strict: any step failing exits non-zero with the error on
// stderr. Both servers are spawned here (debug `veyra bidi
// --port 0` and `veyra devtools --port 0`) and killed in
// `finally`.
//
// Usage: node raw-session-preload-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const WebSocket = require('ws');

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>t</title>' +
  '<body style="margin:0"><div id="x">x</div></body>';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const port = fixture.address().port;
  const pageUrl = `http://127.0.0.1:${port}/page`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const match = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });
  console.error(`[raw-session-preload] bidi server at ${wsUrl}, fixture at ${pageUrl}`);

  // One raw-WS BiDi client: `call` resolves with the reply,
  // events are collected in `events`.
  async function connectClient(label) {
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
      ws.onerror = () => reject(new Error(`WebSocket connect failed (${label})`));
      setTimeout(() => reject(new Error(`WebSocket open timeout 10s (${label})`)), 10000);
    });
    function call(method, params = {}) {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
        pending.set(id, (reply) => {
          clearTimeout(timeout);
          resolve(reply);
        });
        ws.send(JSON.stringify({ id, method, params }));
      });
    }
    return { ws, call, events, close: () => ws.close() };
  }

  function expectSuccess(reply, method) {
    if (reply.type !== 'success') {
      fail(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  function expectError(reply, method, error) {
    if (reply.type !== 'error' || reply.error !== error) {
      fail(`${method} expected error ${JSON.stringify(error)}, got ${JSON.stringify(reply)}`);
    }
  }

  async function evalTitle(client, context) {
    const r = expectSuccess(
      await client.call('script.evaluate', {
        expression: 'document.title',
        target: { context },
        awaitPromise: false,
      }),
      `script.evaluate document.title on ${context}`,
    );
    return r.result?.value;
  }

  async function newTab(client, label) {
    const created = expectSuccess(
      await client.call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      `browsingContext.create (${label})`,
    );
    return created.context;
  }

  async function navigate(client, context, label) {
    expectSuccess(
      await client.call('browsingContext.navigate', { context, url: pageUrl, wait: 'complete' }),
      `browsingContext.navigate (${label})`,
    );
  }

  let cdpServer = null;
  try {
    const a = await connectClient('A');
    const b = await connectClient('B');
    expectSuccess(await a.call('session.new', { capabilities: {} }), 'session.new (A)');
    expectSuccess(await b.call('session.new', { capabilities: {} }), 'session.new (B)');
    const ctxA = await newTab(a, 'A');
    const ctxB1 = await newTab(b, 'B1');

    // A adds its script (title += 'a').
    const scriptA = expectSuccess(
      await a.call('script.addPreloadScript', {
        functionDeclaration: "document.title += 'a';",
      }),
      'script.addPreloadScript (A)',
    );
    if (typeof scriptA.script !== 'string' || scriptA.script.length === 0) {
      fail(`A add returned no script id: ${JSON.stringify(scriptA)}`);
    }

    // INFO (not gated): while A is alive, A's script runs on
    // B's tab — the recorded §4 deviation.
    await navigate(b, ctxB1, 'B1 while A alive');
    const whileAlive = await evalTitle(b, ctxB1);
    console.error(`[raw-session-preload] INFO while-A-alive: B tab title=${JSON.stringify(whileAlive)} (deviation, not gated)`);

    // (3) cross-remove: B cannot remove A's script.
    expectError(
      await b.call('script.removePreloadScript', { script: scriptA.script }),
      'script.removePreloadScript (B on A id)',
      'no such script',
    );
    console.error('[raw-session-preload] (3) OK: cross-session removal rejected');

    // (4) own-remove: A adds a second script, removes it, and
    // it does not run — while the first script still does.
    const scriptA2 = expectSuccess(
      await a.call('script.addPreloadScript', {
        functionDeclaration: "document.title += 'b';",
      }),
      'script.addPreloadScript (A2)',
    );
    expectSuccess(
      await a.call('script.removePreloadScript', { script: scriptA2.script }),
      'script.removePreloadScript (A own)',
    );
    await navigate(a, ctxA, 'A after own-remove');
    const afterOwnRemove = await evalTitle(a, ctxA);
    if (afterOwnRemove !== 'ta') {
      fail(`(4) expected title 'ta' on A after own-remove, got ${JSON.stringify(afterOwnRemove)}`);
    }
    console.error('[raw-session-preload] (4) OK: own removal is targeted');

    // (1) prune-on-end: A ends (session.end + connection close);
    // B's fresh tab must not see A's script.
    expectSuccess(await a.call('session.end'), 'session.end (A)');
    a.close();
    const ctxB2 = await newTab(b, 'B2');
    await navigate(b, ctxB2, 'B2 after A ended');
    const afterEnd = await evalTitle(b, ctxB2);
    if (afterEnd !== 't') {
      fail(`(1) expected title 't' on B2 after A ended, got ${JSON.stringify(afterEnd)}`);
    }
    console.error('[raw-session-preload] (1) OK: session-end prune');

    // (2) prune-on-close: C adds a script, then disconnects
    // WITHOUT session.end; B's fresh tab must not see it.
    const c = await connectClient('C');
    expectSuccess(await c.call('session.new', { capabilities: {} }), 'session.new (C)');
    const scriptC = expectSuccess(
      await c.call('script.addPreloadScript', {
        functionDeclaration: "document.title += 'c';",
      }),
      'script.addPreloadScript (C)',
    );
    if (typeof scriptC.script !== 'string') fail(`C add returned no script id: ${JSON.stringify(scriptC)}`);
    c.close();
    await sleep(500);
    const ctxB3 = await newTab(b, 'B3');
    await navigate(b, ctxB3, 'B3 after C disconnected');
    const afterClose = await evalTitle(b, ctxB3);
    if (afterClose !== 't') {
      fail(`(2) expected title 't' on B3 after C disconnected, got ${JSON.stringify(afterClose)}`);
    }
    console.error('[raw-session-preload] (2) OK: connection-close prune');

    // (6) order-kept: B's two scripts run in registration order.
    expectSuccess(
      await b.call('script.addPreloadScript', {
        functionDeclaration: "document.title += 'a';",
      }),
      'script.addPreloadScript (B order 1)',
    );
    expectSuccess(
      await b.call('script.addPreloadScript', {
        functionDeclaration: "document.title += 'b';",
      }),
      'script.addPreloadScript (B order 2)',
    );
    await navigate(b, ctxB3, 'B3 order');
    const ordered = await evalTitle(b, ctxB3);
    if (ordered !== 'tab') {
      fail(`(6) expected title 'tab' on B3, got ${JSON.stringify(ordered)}`);
    }
    console.error('[raw-session-preload] (6) OK: M115 order kept');

    // (5) cdp-untouched: a CDP script runs on a CDP-driven tab
    // after A ended AND after B ends. (CDP is a separate server
    // / engine — this verifies the shared AddInitScript path
    // with owner=Global still works end to end, and that BiDi
    // session lifecycle cannot touch CDP scripts.)
    cdpServer = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
    let cdpOut = '';
    let cdpErr = '';
    cdpServer.stdout.on('data', (d) => {
      cdpOut += d.toString();
    });
    cdpServer.stderr.on('data', (d) => {
      cdpErr += d.toString();
    });
    const cdpPort = await new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`cdp server did not print its port in 10s; stdout=${cdpOut} stderr=${cdpErr}`)),
        10000,
      );
      const check = () => {
        const m = cdpOut.match(/listening on 127\.0\.0\.1:(\d+)/);
        if (m) {
          clearTimeout(timer);
          resolve(Number(m[1]));
        }
      };
      cdpServer.stdout.on('data', check);
      cdpServer.on('exit', (code) => {
        clearTimeout(timer);
        reject(new Error(`cdp server exited early with code ${code}; stderr=${cdpErr}`));
      });
      check();
    });
    const list = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
    const page = list.find((e) => e.type === 'page');
    if (!page) fail('no page target in CDP /json/list');
    const cdpWs = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      cdpWs.on('open', resolve);
      cdpWs.on('error', reject);
      setTimeout(() => reject(new Error('CDP WebSocket open timeout 10s')), 10000);
    });
    let cdpId = 0;
    const cdpPending = new Map();
    cdpWs.on('message', (data) => {
      const value = JSON.parse(data.toString());
      if (value.id !== undefined && cdpPending.has(value.id)) {
        cdpPending.get(value.id)(value);
        cdpPending.delete(value.id);
      }
    });
    const cdpSend = (method, params) =>
      new Promise((resolve) => {
        const mid = ++cdpId;
        cdpPending.set(mid, resolve);
        const msg = { id: mid, method };
        if (params !== undefined) msg.params = params;
        cdpWs.send(JSON.stringify(msg));
      });
    async function cdpTitle() {
      const r = await cdpSend('Runtime.evaluate', { expression: 'document.title', returnByValue: true });
      if (r.result === undefined) fail(`CDP Runtime.evaluate failed: ${JSON.stringify(r)}`);
      return r.result.result.value;
    }
    async function pollCdpTitle(expected, what) {
      const deadline = Date.now() + 5000;
      for (;;) {
        const title = await cdpTitle();
        if (title === expected) return;
        if (Date.now() > deadline) fail(`${what}: title never became ${JSON.stringify(expected)}, last=${JSON.stringify(title)}`);
        await sleep(100);
      }
    }
    const cdpEnable = await cdpSend('Page.enable', {});
    if (cdpEnable.result === undefined) fail(`CDP Page.enable failed: ${JSON.stringify(cdpEnable)}`);
    const cdpAdd = await cdpSend('Page.addScriptToEvaluateOnNewDocument', {
      source: "document.title += 'c';",
    });
    if (cdpAdd.result === undefined) fail(`CDP addScript failed: ${JSON.stringify(cdpAdd)}`);
    const cdpNav = await cdpSend('Page.navigate', { url: pageUrl });
    if (cdpNav.result === undefined) fail(`CDP Page.navigate failed: ${JSON.stringify(cdpNav)}`);
    await pollCdpTitle('tc', '(5) CDP script first run');
    // Now end B too, and navigate the CDP tab again — the CDP
    // script must still run.
    expectSuccess(await b.call('session.end'), 'session.end (B)');
    b.close();
    const cdpNav2 = await cdpSend('Page.navigate', { url: pageUrl });
    if (cdpNav2.result === undefined) fail(`CDP Page.navigate (2nd) failed: ${JSON.stringify(cdpNav2)}`);
    await pollCdpTitle('tc', '(5) CDP script after B ended');
    console.error('[raw-session-preload] (5) OK: CDP script untouched by BiDi session lifecycle');

    console.error('[raw-session-preload] ALL 6 PASS');
  } finally {
    if (cdpServer) cdpServer.kill('SIGTERM');
    server.kill('SIGTERM');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[raw-session-preload] FAIL: ${err.message}`);
  process.exit(1);
});
