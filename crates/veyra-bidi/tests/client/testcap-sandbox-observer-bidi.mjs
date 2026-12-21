// Capability gate (TEST_CAPABILITY_PLAN §3.5 item 5): MutationObserver
// cross-realm — the shared mutation log (M111).
//
// Puppeteer drives the page (main realm); a raw-WS BiDi client performs the
// cross-realm operations (named sandbox "iso").
//
// Assertions (4):
//   (1) Observer registered in MAIN fires when the SANDOX appends a child
//       to the observed node (shared mutation log, main direction).
//   (2) Observer registered in the SANDBOX fires when MAIN appends a child
//       (shared mutation log, reverse direction).
//   (3) The delivered record is a real childList record: `addedNodes`
//       contains the appended node (type + tag, read from the main realm).
//   (4) `takeRecords()` after delivery returns an empty array (queue drained).
//
// The server is spawned here (debug `veyra bidi --port 0`) and killed in
// `finally`. Usage: node testcap-sandbox-observer-bidi.mjs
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
  '<!doctype html><html><head><title>Observer Fixture</title></head>' +
  '<body style="margin:0"><div id="x"><span>one</span></div><div id="y"></div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;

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
  console.error(`[testcap-sandbox-observer-bidi] server at ${wsUrl}`);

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
      console.error(`[testcap-sandbox-observer-bidi] ${step} OK`);
    };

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
        fail(method, `failed: ${JSON.stringify(reply)}`);
      }
      return reply.result;
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
    const ctxEntry = (tree.contexts ?? []).find((c) => c.url === pageUrl);
    if (!ctxEntry) {
      fail('find context', `no context with url ${pageUrl} in ${JSON.stringify(tree)}`);
    }
    const context = ctxEntry.context;
    const rawEval = async (expression, target, extra = {}) => {
      const r = await call('script.evaluate', { expression, target, ...extra });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const rawEvalValue = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result;
    };

    // Poll a main-realm predicate through Puppeteer (drains jobs each poll).
    const waitForMain = async (fnSource, what, timeoutMs = 5000) => {
      const deadline = Date.now() + timeoutMs;
      for (;;) {
        const v = await page.evaluate(fnSource);
        if (v) return v;
        if (Date.now() > deadline) fail(what, `not true within ${timeoutMs} ms`);
        await sleep(50);
      }
    };
    // Poll a sandbox-realm predicate through the raw client.
    const waitForSandbox = async (expression, what, timeoutMs = 5000) => {
      const deadline = Date.now() + timeoutMs;
      for (;;) {
        const r = await rawEvalValue(expression, { context, sandbox: 'iso' });
        if (r?.type === 'boolean' && r.value === true) return true;
        if (Date.now() > deadline) fail(what, `not true within ${timeoutMs} ms`);
        await sleep(50);
      }
    };

    // (1) Observer in MAIN, mutation from the SANDBOX.
    await page.evaluate(() => {
      window.__mut = 0;
      window.__records = null;
      window.__obs = new MutationObserver((records) => {
        window.__mut += 1;
        window.__records = records.map((r) => ({
          type: r.type,
          added: Array.from(r.addedNodes).map((n) => n.nodeName),
        }));
      });
      window.__obs.observe(document.querySelector('#x'), { childList: true });
      return true;
    });
    await rawEval(
      "document.querySelector('#x').appendChild(document.createElement('span'))",
      { context, sandbox: 'iso' },
    );
    await waitForMain(() => window.__mut >= 1, '(1) main observer fired on sandbox mutation');
    eq(await page.evaluate(() => window.__mut), 1, '(1) main observer fired exactly once');

    // (3) The record is a real childList record with the added node.
    const recs = await page.evaluate(() => window.__records);
    if (!Array.isArray(recs) || recs.length !== 1 || recs[0].type !== 'childList' ||
        JSON.stringify(recs[0].added) !== JSON.stringify(['SPAN'])) {
      fail('(3) record shape', `expected [{type:'childList',added:['SPAN']}], got ${JSON.stringify(recs)}`);
    }
    console.error('[testcap-sandbox-observer-bidi] (3) childList record with added SPAN OK');

    // (4) takeRecords() after delivery is empty (queue drained).
    eq(await page.evaluate(() => window.__obs.takeRecords().length), 0, '(4) takeRecords empty after delivery');

    // (2) Observer in the SANDBOX, mutation from MAIN (reverse direction).
    await rawEval(
      `window.__mutS = 0;
       window.__obsS = new MutationObserver(() => { window.__mutS += 1; });
       window.__obsS.observe(document.querySelector('#y'), { childList: true });`,
      { context, sandbox: 'iso' },
    );
    await page.evaluate(() => {
      document.querySelector('#y').appendChild(document.createElement('em'));
      return true;
    });
    await waitForSandbox('window.__mutS >= 1', '(2) sandbox observer fired on main mutation');
    console.error('[testcap-sandbox-observer-bidi] (2) sandbox observer fired on main mutation OK');

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
    console.log(JSON.stringify({ ok: true }));
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[testcap-sandbox-observer-bidi] FAILED: ${err.message}`);
  try { server.kill('SIGKILL'); } catch { /* already dead */ }
  try { fixture.close(); } catch { /* already closed */ }
  code = 1;
}
process.exit(code);
