// M119 Gate 1 — BiDi: `window.onload` / `body.onload` unification.
//
// The spec has ONE shared `load` handler slot on the window
// (WHATWG HTML §8.1.8.1: the body's `onload` — attribute or
// IDL — IS the window's handler; `<body onload="alert(this)">`
// shows "[object Window]"). Pre-M119 Veyra had two slots —
// `window.onload` in `window_listeners` and the body's entry
// in `node_on_handlers` — and `dispatch_load` ran BOTH, so a
// page with both set fired twice; the body's entry ran with
// `this` = the body wrapper; and a sandbox realm's window
// `load` listeners never fired at all.
//
// Assertions (8), one fresh page each unless noted:
//   (double-fire-A) body `onload` attribute + a head script
//        setting `window.onload` (the later writer) → the
//        window handler fires exactly once, the attribute
//        zero times.
//   (double-fire-B) head script `window.onload` first, body
//        script `document.body.onload` second (the later
//        writer) → the body handler fires exactly once, the
//        window one zero times, with `this` = window.
//   (readback) `document.body.onload = f` reads back through
//        `window.onload`, `window.onload = g` reads back
//        through `document.body.onload`, and `null` via either
//        accessor clears both.
//   (this-window-attr) a body `onload` attribute alone fires
//        exactly once, with `this` = window.
//   (this-window-idl) (covered by double-fire-B's `this` —
//        kept as its own line for clarity; see summary.)
//   (sandbox-load) a sandboxed preload script registers a
//        `load` listener AND `window.onload` in the 'iso'
//        realm; after navigation both fire exactly once.
//   (sandbox-no-retrofire) a sandbox `window.onload` set
//        AFTER the load does NOT retro-fire (counters stay 1).
//   (control-addEventListener-silent) the body's
//        `addEventListener("load")` does NOT fire on window
//        load (M110 contract, unchanged).
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
// Usage: node puppeteer-onload-unification-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// --- Fixtures -------------------------------------------------------
// /a: order A — head script writes window.onload (later writer),
//     body carries an onload attribute + an addEventListener
//     control. /b: order B — head script writes window.onload,
//     body script writes document.body.onload (later writer).
// /c: read-back page. /d: blank page for the sandbox case.
// /e: body-attribute-only page (the `this` probe).
const pageA =
  '<!doctype html><html><head><title>a</title><script>' +
  'window.__win = 0; window.__body = 0; window.__bodyListener = 0;' +
  'window.onload = () => { window.__win = window.__win + 1; window.__winThis = (this === window); };' +
  '</script></head>' +
  '<body onload="window.__body = window.__body + 1">' +
  '<script>document.body.addEventListener("load", () => { window.__bodyListener = window.__bodyListener + 1; });</script>' +
  '</body></html>';
const pageB =
  '<!doctype html><html><head><title>b</title><script>' +
  'window.__win = 0; window.__body = 0;' +
  'window.onload = () => { window.__win = window.__win + 1; };' +
  '</script></head><body><script>' +
  'document.body.onload = function() { window.__body = window.__body + 1; window.__bodyThis = (this === window); };' +
  '</script></body></html>';
const pageC =
  '<!doctype html><html><head><title>c</title></head><body><script>' +
  'window.__f = function() {}; window.__g = function() {};' +
  'document.body.onload = window.__f;' +
  '</script></body></html>';
const pageD =
  '<!doctype html><html><head><title>d</title></head><body></body></html>';
const pageE =
  '<!doctype html><html><head><title>e</title></head>' +
  '<body onload="window.__attr = (window.__attr || 0) + 1; window.__attrThis = (this === window)">' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const pages = { '/a': pageA, '/b': pageB, '/c': pageC, '/d': pageD, '/e': pageE };
  const body = pages[req.url] ?? pageD;
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(body);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = (p) => `http://127.0.0.1:${port}${p}`;

const failures = [];
const check = (name, ok, detail = '') => {
  console.error(
    `[puppeteer-onload-unification-bidi] ${ok ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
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
    // --- Raw-WS BiDi client (sandbox realm + preloads). ---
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

    // (double-fire-A) Head-script window.onload is the later
    // writer: it fires once, the body attribute zero times.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl('/a'), { timeout: 30_000 });
      const state = await page.evaluate(() => ({
        win: window.__win,
        body: window.__body,
        listener: window.__bodyListener,
        winThis: window.__winThis,
      }));
      summary.doubleFireA = state;
      check(
        'double-fire-A',
        state.win === 1 && state.body === 0,
        `win=${state.win} body=${state.body}`,
      );
      check(
        'control-addEventListener-silent',
        state.listener === 0,
        `listener=${state.listener}`,
      );
      check('this-window-win', state.winThis === true, `winThis=${state.winThis}`);
      await page.close();
    }

    // (double-fire-B) Body-script body.onload is the later
    // writer: it fires once, the window one zero times, with
    // `this` = window.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl('/b'), { timeout: 30_000 });
      const state = await page.evaluate(() => ({
        win: window.__win,
        body: window.__body,
        bodyThis: window.__bodyThis,
      }));
      summary.doubleFireB = state;
      check(
        'double-fire-B',
        state.body === 1 && state.win === 0,
        `body=${state.body} win=${state.win}`,
      );
      check('this-window-idl', state.bodyThis === true, `bodyThis=${state.bodyThis}`);
      await page.close();
    }

    // (readback) Both accessors are views of one slot; `null`
    // via either clears both.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl('/c'), { timeout: 30_000 });
      const state = await page.evaluate(() => {
        const out = {};
        out.bodyToWindow = window.onload === window.__f;
        out.bodyReadback = document.body.onload === window.__f;
        window.onload = window.__g;
        out.windowToBody = document.body.onload === window.__g;
        window.onload = null;
        out.nullViaWindow = document.body.onload === null;
        document.body.onload = window.__f;
        document.body.onload = null;
        out.nullViaBody = window.onload === null;
        return out;
      });
      summary.readback = state;
      check(
        'readback',
        state.bodyToWindow && state.bodyReadback && state.windowToBody &&
          state.nullViaWindow && state.nullViaBody,
        JSON.stringify(state),
      );
      await page.close();
    }

    // (this-window-attr) A body `onload` attribute alone fires
    // once, with `this` = window.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl('/e'), { timeout: 30_000 });
      const state = await page.evaluate(() => ({
        attr: window.__attr,
        attrThis: window.__attrThis,
      }));
      summary.thisWindowAttr = state;
      check(
        'this-window-attr',
        state.attr === 1 && state.attrThis === true,
        `attr=${state.attr} attrThis=${state.attrThis}`,
      );
      await page.close();
    }

    // (sandbox-load) + (sandbox-no-retrofire): a sandboxed
    // preload registers a `load` listener AND `window.onload`
    // in the 'iso' realm; after navigation both fire exactly
    // once, and a handler set after the load does not
    // retro-fire.
    {
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      await page.goto(pageUrl('/d'), { timeout: 30_000 });
      const ctx = await contextOf(pageUrl('/d'));
      const preload = ok(
        await call('script.addPreloadScript', {
          functionDeclaration:
            '() => { window.__sbxListener = 0; window.__sbxOnload = 0; ' +
            'window.addEventListener("load", () => { window.__sbxListener = window.__sbxListener + 1; }); ' +
            'window.onload = () => { window.__sbxOnload = window.__sbxOnload + 1; }; }',
          contexts: [ctx],
          sandbox: 'iso',
        }),
        'script.addPreloadScript (iso)',
      );
      const sbx = { context: ctx, sandbox: 'iso' };
      await page.goto(pageUrl('/d'), { timeout: 30_000 });
      const listener = numOf((await rawEval('window.__sbxListener', sbx)).result);
      const onload = numOf((await rawEval('window.__sbxOnload', sbx)).result);
      summary.sandboxLoad = { listener, onload };
      check(
        'sandbox-load',
        listener === 1 && onload === 1,
        `listener=${listener} onload=${onload}`,
      );
      // A handler set AFTER the load must not retro-fire.
      await rawEval(
        'window.onload = () => { window.__sbxOnload = window.__sbxOnload + 1; }',
        sbx,
      );
      await sleep(300);
      const onloadAfter = numOf((await rawEval('window.__sbxOnload', sbx)).result);
      summary.sandboxNoRetrofire = { onloadAfter };
      check(
        'sandbox-no-retrofire',
        onloadAfter === 1,
        `onloadAfter=${onloadAfter}`,
      );
      ok(
        await call('script.removePreloadScript', { script: preload.script }),
        'script.removePreloadScript (iso)',
      );
      await page.close();
    }

    console.log(JSON.stringify({ ok: failures.length === 0, failures, ...summary }));
    if (failures.length > 0) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  code = 1;
  console.error(`[puppeteer-onload-unification-bidi] FAIL: ${e.message}`);
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
