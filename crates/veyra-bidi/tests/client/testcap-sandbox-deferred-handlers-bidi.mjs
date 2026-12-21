// Capability gate (TEST_CAPABILITY_PLAN §3.5 items 7–8): inline `on*`
// handlers dispatched from a sandbox, and main-realm listeners on
// sandbox dispatch (M111 dispatch rules).
//
// Puppeteer drives the page (main realm); a raw-WS BiDi client performs the
// cross-realm operations (named sandbox "iso").
//
// Assertions (6) — CORRECTED in M121 (parent): the deferred drain
// (M111–M113) is DELETED; a sandbox dispatch now runs the main
// realm's listeners AND inline handlers SYNCHRONOUSLY inside the
// merged walk, against a main-realm wrapper of the shared
// EventState. The (7a)/(8a-sync) expectations flip from "silent
// inside" to "fired inside"; (7b)/(8a-deferred) hold (already
// fired, visible after the command). Filenames kept (M112
// precedent).
//   (7a) Inline `onclick` dispatched from the SANDBOX runs in MAIN
//        SYNCHRONOUSLY: inside the same sandbox `script.evaluate`
//        — after the `click()` — the handler's side effect
//        (document.title) IS visible.
//   (7b) After that command returns, the main realm sees the side effect
//        (`document.title === 'handled'`).
//   (8a-sync) An `addEventListener('click')` registered in MAIN DOES
//        fire SYNCHRONOUSLY inside the sandbox dispatch (measured
//        via the shared-DOM title inside the sandbox evaluate).
//   (8a-deferred) The same listener's fire is visible after the
//        command (it already fired inside the walk).
//   (8b) CONTROL: the same listener DOES fire when the click is
//        dispatched from the MAIN realm — with `window.__fired`
//        reset to `false` first (M121: the old (8b) read a stale
//        `true` left by (8a), so it proved nothing on its own).
//   (iso) The sandbox cannot see main globals (`window.__fired`).
//
// All assertions run even if an earlier one fails; the script exits 1 if
// any failed (summary JSON on stdout, per-assertion lines on stderr).
// The server is spawned here (debug `veyra bidi --port 0`) and killed in
// `finally`. Usage: node testcap-sandbox-deferred-handlers-bidi.mjs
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
  '<!doctype html><html><head><title>Defer Fixture</title></head>' +
  '<body style="margin:0">' +
  '<button id="b" onclick="document.title=\'handled\'">B</button>' +
  '<button id="c">C</button>' +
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
  console.error(`[testcap-sandbox-deferred-handlers-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
  console.error(`[testcap-sandbox-deferred-handlers-bidi] server at ${wsUrl}`);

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

    // (7a) M121: SYNCHRONOUS — inside the sandbox evaluate, after
    // click(), the handler's side effect IS visible (the merged
    // walk ran the main realm's inline handler in the same walk).
    const titleInside = await rawEvalStr(
      "document.querySelector('#b').click(); document.title",
      { context, sandbox: 'iso' },
    );
    check('(7a) handler runs synchronously inside sandbox evaluate',
      titleInside === 'handled', `title inside evaluate: ${JSON.stringify(titleInside)}`);

    // (7b) After the command returns, the main realm sees the effect.
    const deadline = Date.now() + 5000;
    let titleAfter = '';
    for (;;) {
      titleAfter = await page.evaluate(() => document.title);
      if (titleAfter === 'handled') break;
      if (Date.now() > deadline) break;
      await sleep(50);
    }
    check('(7b) handler ran (already fired inside, visible after command)',
      titleAfter === 'handled', `title still ${JSON.stringify(titleAfter)} after 5s`);

    // (8a-sync) M121: main addEventListener DOES fire synchronously
    // inside the sandbox dispatch — measured via the shared-DOM title
    // inside the sandbox evaluate (the sandbox cannot see main
    // globals, so `window.__fired` is unreadable from there).
    // (8a-deferred) The fire is visible after the command (it
    // already fired inside the walk).
    await page.evaluate(() => {
      window.__fired = false;
      document.title = 'Defer Fixture';
      document.querySelector('#c').addEventListener('click', () => {
        window.__fired = true;
        document.title = 'fired';
      });
      return true;
    });
    const titleInside8a = await rawEvalStr(
      "document.querySelector('#c').click(); document.title",
      { context, sandbox: 'iso' },
    );
    check('(8a-sync) main listener fires synchronously INSIDE sandbox evaluate',
      titleInside8a === 'fired', `title inside evaluate: ${JSON.stringify(titleInside8a)}`);
    // The listener already fired inside the walk, so this read sees
    // `true` without any drain.
    const firedAfterDrain = await page.evaluate(() => window.__fired);
    check('(8a-deferred) main listener fired (visible after command)',
      firedAfterDrain === true, `__fired: ${JSON.stringify(firedAfterDrain)}`);

    // (8b) CONTROL: the same listener DOES fire on main dispatch.
    // M121 nit fix: reset `window.__fired` first — before M121
    // this read a stale `true` left by (8a) and proved nothing.
    const firedAfterMain = await page.evaluate(() => {
      window.__fired = false;
      document.querySelector('#c').click();
      return window.__fired;
    });
    check('(8b) main listener fires on main dispatch',
      firedAfterMain === true, `__fired: ${JSON.stringify(firedAfterMain)}`);

    // (iso) Sanity: the sandbox cannot see main globals (isolation still
    // holds after the handler traffic above).
    const sandboxSeesFired = await rawEvalBool('typeof window.__fired === "undefined"', { context, sandbox: 'iso' });
    check('(iso) sandbox sees no __fired',
      sandboxSeesFired === true, `typeof __fired in sandbox: ${JSON.stringify(sandboxSeesFired)}`);

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[testcap-sandbox-deferred-handlers-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
