// M118 Gate 1 — BiDi: module namespace identity across realms.
//
// The same ES module imported in two realms (main vs a sandbox)
// must give DISTINCT namespace objects, run its body once PER
// realm, and keep exported mutable state isolated per realm —
// the spec rule is one module map per realm. A direct
// cross-realm `===` is not observable (a namespace object from
// one realm cannot be passed into the other for comparison), so
// the gate asserts the OBSERVABLE consequences: the side-effect
// counter runs once per realm, and a mutation of an exported
// binding in one realm does not show in the other.
//
// Assertions (5):
//   (main-import) main `await import('/m.js')` works, x === 1,
//        body ran once (`window.__runs === 1` in main).
//   (sandbox-import) sandbox `await import('/m.js')` works at
//        all — no referrer / cross-origin error on a
//        same-origin URL — and returns x === 1.
//   (body-once-per-realm) sandbox `window.__runs === 1` and
//        main `window.__runs` is still 1 (neither shared nor
//        double-evaluated).
//   (mutation-isolated) main setX(42) reads back 42 in main,
//        but the sandbox still reads getX() === 1.
//   (same-realm-identity) main `import()` twice returns `===`
//        identical namespaces, and the body still ran once.
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
// Usage: node puppeteer-module-identity-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Module Identity Fixture</title></head>' +
  '<body style="margin:0"><div id="x">x</div></body></html>';
const moduleSrc =
  'window.__runs = (window.__runs || 0) + 1;\n' +
  'export let x = 1;\n' +
  'export function setX(v) { x = v; }\n' +
  'export function getX() { return x; }\n';

const fixture = http.createServer((req, res) => {
  if (req.url === '/m.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(moduleSrc);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;

const failures = [];
const check = (name, ok, detail = '') => {
  console.error(
    `[puppeteer-module-identity-bidi] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
  );
  if (!ok) failures.push(name);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
const summary = {};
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
    // --- Raw-WS BiDi client (named sandbox). ---
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    ws.onmessage = (msg) => {
      let value;
      try {
        value = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (value.type === 'event') return;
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
        throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
      }
      return reply.result;
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    ok(await call('session.subscribe', { events: ['script'] }), 'session.subscribe');

    const rawEval = async (expression, target, awaitPromise = false) => {
      const r = await call('script.evaluate', {
        expression,
        target,
        awaitPromise,
      });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const contextOf = async (url) => {
      const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
      const entry = (tree.contexts ?? []).find((c) => c.url === url);
      if (!entry) throw new Error(`no context with url ${url}`);
      return entry.context;
    };
    const numOf = (remote) => {
      if (remote?.type !== 'number') {
        throw new Error(`expected a number remote value, got ${JSON.stringify(remote)}`);
      }
      return remote.value;
    };

    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 30_000 });
    const ctx = await contextOf(pageUrl);
    // Register the sandbox realm up front (M107), so the
    // sandbox evaluates below run in a known realm.
    ok(
      await call('script.createRealm', { type: 'window', context: ctx, sandbox: 'iso' }),
      'script.createRealm (iso)',
    );
    const sbx = { context: ctx, sandbox: 'iso' };

    // (main-import) Main realm dynamic import: works, x === 1,
    // body ran once.
    {
      const [x, runs] = await page.evaluate(async () => {
        const ns = await import('/m.js');
        return [ns.x, window.__runs];
      });
      summary.mainImport = { x, runs };
      check('main-import', x === 1 && runs === 1, `x=${x} runs=${runs}`);
    }

    // (sandbox-import) Sandbox dynamic import: works at all
    // (same-origin relative URL from an evaluate — the
    // referrer falls back to the document URL) and returns
    // x === 1.
    {
      const r = await rawEval(
        "import('/m.js').then(ns => ns.x)",
        sbx,
        true,
      );
      const x = numOf(r.result);
      summary.sandboxImport = { x };
      check('sandbox-import', x === 1, `x=${x}`);
    }

    // (body-once-per-realm) The body ran once in the sandbox
    // realm and still once in main — not shared, not doubled.
    {
      const sbxRuns = numOf((await rawEval('window.__runs', sbx)).result);
      const mainRuns = await page.evaluate(() => window.__runs);
      summary.bodyOncePerRealm = { sbxRuns, mainRuns };
      check('body-once-per-realm', sbxRuns === 1 && mainRuns === 1, `sbx=${sbxRuns} main=${mainRuns}`);
    }

    // (mutation-isolated) Mutate the exported binding in main;
    // the sandbox still sees the original value.
    {
      const mainX = await page.evaluate(async () => {
        const ns = await import('/m.js');
        ns.setX(42);
        return ns.getX();
      });
      const r = await rawEval(
        "import('/m.js').then(ns => ns.getX())",
        sbx,
        true,
      );
      const sbxX = numOf(r.result);
      summary.mutationIsolated = { mainX, sbxX };
      check('mutation-isolated', mainX === 42 && sbxX === 1, `main=${mainX} sbx=${sbxX}`);
    }

    // (same-realm-identity) Two imports in main give the same
    // namespace object, and the body still ran once.
    {
      const same = await page.evaluate(async () => {
        const a = await import('/m.js');
        const b = await import('/m.js');
        return a === b;
      });
      const runs = await page.evaluate(() => window.__runs);
      summary.sameRealmIdentity = { same, runs };
      check('same-realm-identity', same === true && runs === 1, `same=${same} runs=${runs}`);
    }

    console.log(JSON.stringify({ ok: failures.length === 0, failures, ...summary }));
    if (failures.length > 0) code = 1;
    await page.close();
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[puppeteer-module-identity-bidi] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
