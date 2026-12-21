// M113 Gate 1 — BiDi: `window.dispatchEvent` from a sandbox realm.
// The main realm's window listeners (`addEventListener` AND the
// `on*` IDL handler — both entries in `window_listeners`, M101)
// must fire SYNCHRONOUSLY inside the sandbox dispatch (M121:
// the deferred drain is DELETED; the merged walk runs the main
// realm's window listeners in the same walk).
//
// Puppeteer drives the page (main realm); a raw-WS BiDi client
// performs the cross-realm operations (named sandbox "iso").
//
// Event type is 'message' throughout: the plan's literal 'ping'
// has no `window.onping` IDL (not one of the 94 M101 names —
// setting it would only create an expando, not a listener), so
// 'message' / `onmessage` is used instead (see eval §2). The
// semantics are identical: an arbitrary window event type with
// an IDL handler.
//
// Assertions (6) — CORRECTED in M121: (sync) flips to "fires
// inside"; (deferred)/(deferred-on) hold (already fired,
// visible after the command, still exactly once).
//   (sync) Inside the sandbox evaluate, after
//        `window.dispatchEvent(new Event('message'))`, the main
//        listener HAS fired (shared-DOM title 'msg-1').
//   (deferred) After the next main command, the main
//        `addEventListener('message')` HAS fired, exactly once
//        (it fired inside the walk; no second fire).
//   (deferred-on) The main `window.onmessage` IDL handler HAS
//        fired as well (same merged walk).
//   (sandbox-self) The SANDBOX's own `window.addEventListener`
//        fires synchronously inside the sandbox evaluate.
//   (control) A main-realm `window.dispatchEvent` fires the main
//        listener synchronously (proves the listener works and
//        main dispatch is unchanged). Counters, not booleans, so
//        the control value is not absorbed by the deferred check
//        (M112 nit, avoided by design).
//   (iso) The sandbox sees no main globals.
//
// All assertions run even if an earlier one fails; the script exits 1 if
// any failed (summary JSON on stdout, per-assertion lines on stderr).
// The server is spawned here (debug `veyra bidi --port 0`) and killed in
// `finally`. Usage: node puppeteer-window-dispatch-bidi.mjs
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
  '<!doctype html><html><head><title>Window Fixture</title></head>' +
  '<body style="margin:0">' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[puppeteer-window-dispatch-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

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
  console.error(`[puppeteer-window-dispatch-bidi] server at ${wsUrl}`);

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 30_000 });

    // --- Raw-WS BiDi client on the same server (named sandbox). ---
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
    const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
    const ctxEntry = (tree.contexts ?? []).find((c) => c.url === pageUrl);
    if (!ctxEntry) {
      throw new Error(`no context with url ${pageUrl} in ${JSON.stringify(tree)}`);
    }
    const context = ctxEntry.context;
    const rawEval = async (expression, target, extra = {}) => {
      const r = await call('script.evaluate', { expression, target, ...extra });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const rawEvalStr = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result?.type === 'string' ? r.result.value : undefined;
    };
    const rawEvalBool = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result?.type === 'boolean' ? r.result.value : undefined;
    };

    // Main-realm setup: a counting `addEventListener` (sets the
    // shared-DOM title) and a counting `window.onmessage` IDL
    // handler (same drain replay must fire both).
    await page.evaluate(() => {
      window.__n = 0;
      window.__on = 0;
      window.addEventListener('message', () => {
        window.__n += 1;
        document.title = 'msg-' + window.__n;
      });
      window.onmessage = () => { window.__on += 1; };
      return true;
    });

    // (sync) + (sandbox-self): one sandbox evaluate registers the
    // sandbox's OWN listener, dispatches, and reports the shared
    // title (main listener's side effect) plus the sandbox's own
    // counter. The main listener MUST have fired (title 'msg-1');
    // the sandbox's own listener MUST have (synchronously).
    const inside = await rawEvalStr(
      "window.__self = 0; window.addEventListener('message', () => { window.__self += 1; }); window.dispatchEvent(new Event('message')); document.title + '|' + window.__self",
      { context, sandbox: 'iso' },
    );
    check('(sync) main listener fires synchronously INSIDE sandbox evaluate',
      inside === 'msg-1|1', `inside evaluate: ${JSON.stringify(inside)}`);
    check('(sandbox-self) sandbox listener fires synchronously',
      inside !== undefined && inside.endsWith('|1'), `inside evaluate: ${JSON.stringify(inside)}`);

    // (deferred) + (deferred-on): both already fired inside the
    // walk, so this read sees the listener (title 'msg-1', __n 1)
    // and the IDL handler (__on 1). A second read must show the
    // same values (exactly once — no re-queue, no second walk).
    const after = await page.evaluate(() => [document.title, window.__n, window.__on].join('|'));
    const again = await page.evaluate(() => [document.title, window.__n, window.__on].join('|'));
    check('(deferred) main listener fired (visible after command), exactly once',
      after === 'msg-1|1|1' && again === 'msg-1|1|1',
      `after: ${JSON.stringify(after)}, second read: ${JSON.stringify(again)}`);
    check('(deferred-on) main onmessage fired (visible after command)',
      after === 'msg-1|1|1', `after: ${JSON.stringify(after)}`);

    // (control) A main-realm dispatch fires the main listener
    // synchronously (counters prove it: 1 -> 2 in the same
    // evaluate; a broken listener would stay at 1).
    const control = await page.evaluate(() => {
      window.dispatchEvent(new Event('message'));
      return [document.title, window.__n, window.__on].join('|');
    });
    check('(control) main dispatch fires synchronously',
      control === 'msg-2|2|2', `control: ${JSON.stringify(control)}`);

    // (iso) Sanity: the sandbox cannot see main globals.
    const sandboxSeesN = await rawEvalBool('typeof window.__n === "undefined"', { context, sandbox: 'iso' });
    check('(iso) sandbox sees no __n', sandboxSeesN === true, `typeof __n in sandbox: ${JSON.stringify(sandboxSeesN)}`);

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[puppeteer-window-dispatch-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
