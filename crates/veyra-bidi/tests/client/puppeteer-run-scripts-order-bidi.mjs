// M115 Gate 1 — BiDi: `run_scripts` order across realms.
//
// WD §7.6.2 ("run WebDriver BiDi preload scripts") pins
// REGISTRATION order across realms: the algorithm iterates the
// session's preload script map in order and runs each script in
// its own realm (sandbox or document) — so the LAST-REGISTERED
// script wins a shared-DOM write, not "main always wins" (the
// M111 groups-first shape this milestone retires; see eval §2).
//
// Puppeteer drives the pages (goto + title reads); a raw-WS
// BiDi client registers the preloads. Main-realm preloads are
// registered via raw-WS `script.addPreloadScript` without a
// `sandbox` — the same registration path Puppeteer uses under
// the hood — with an explicit `contexts: [ctx]` scope so each
// assertion's scripts run only on its own fresh page (preload
// scripts otherwise persist engine-globally across navigations).
//
// Assertions (8), one fresh page each:
//   (order-main-last) main "main" then sandbox "sbx" → "sbx".
//   (order-sandbox-last) sandbox "sbx" then main "main" → "main".
//   (interleave) main 'a', sandbox 'b', main 'c' (title appends
//        on fixture title "t") → "tabc".
//   (sandbox-order) sandboxes A then B write "a"/"b" → "b".
//   (main-interleave) two main preloads write "m1"/"m2" → "m2".
//   (sandbox-interleave) two preloads in one sandbox write
//        "s1"/"s2" → "s2".
//   (page-after) a page script writing the title beats every
//        init script (init scripts still run before page scripts).
//   (realm) a sandbox preload's global is invisible in main
//        (proves the "sandbox" scripts really ran in a sandbox).
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
// Usage: node puppeteer-run-scripts-order-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>t</title></head>' +
  '<body style="margin:0">' +
  '</body></html>';

const fixturePageScriptHtml =
  '<!doctype html><html><head><title>t</title>' +
  '<script>document.title = \'page\';</script>' +
  '</head><body style="margin:0">' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(req.url.startsWith('/page-script') ? fixturePageScriptHtml : fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[puppeteer-run-scripts-order-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
  console.error(`[puppeteer-run-scripts-order-bidi] server at ${wsUrl}`);

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    // --- Raw-WS BiDi client on the same server. ---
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

    let n = 0;
    // Fresh page + its context id, then `register` (raw-WS
    // addPreloadScript calls, in order) runs, then navigate
    // again so the scripts run on the new document; returns
    // the page title after navigation.
    const runCase = async (register, pagePath = '/page') => {
      n += 1;
      const page = await browser.newPage();
      page.setDefaultTimeout(30_000);
      const url = `http://127.0.0.1:${port}${pagePath}?n=${n}`;
      await page.goto(url, { timeout: 30_000 });
      const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
      const ctxEntry = (tree.contexts ?? []).find((c) => c.url === url);
      if (!ctxEntry) {
        throw new Error(`no context with url ${url} in ${JSON.stringify(tree)}`);
      }
      const context = ctxEntry.context;
      await register(context);
      await page.goto(url, { timeout: 30_000 });
      const title = await page.title();
      return { page, title };
    };
    const preload = async (context, fn, sandbox) => {
      const params = { functionDeclaration: fn, contexts: [context] };
      if (sandbox !== undefined) params.sandbox = sandbox;
      ok(await call('script.addPreloadScript', params), 'script.addPreloadScript');
    };
    const setTitle = (v) => `() => { document.title = '${v}'; }`;
    const appendTitle = (v) => `() => { document.title = document.title + '${v}'; }`;

    // (order-main-last) main registered first, sandbox second:
    // the LAST-registered script wins.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('main'));
        await preload(ctx, setTitle('sbx'), 'iso');
      });
      check('(order-main-last) sandbox registered last wins', title === 'sbx', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (order-sandbox-last) the reverse registration.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('sbx'), 'iso');
        await preload(ctx, setTitle('main'));
      });
      check('(order-sandbox-last) main registered last wins', title === 'main', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (interleave) main 'a', sandbox 'b', main 'c' in that
    // exact order (fixture title "t" + appends).
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, appendTitle('a'));
        await preload(ctx, appendTitle('b'), 'iso');
        await preload(ctx, appendTitle('c'));
      });
      check('(interleave) main/sandbox/main run in registration order', title === 'tabc', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (sandbox-order) sandboxes A then B.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('a'), 'aaa');
        await preload(ctx, setTitle('b'), 'bbb');
      });
      check('(sandbox-order) later-registered sandbox wins', title === 'b', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (main-interleave) two main preloads, registration order.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('m1'));
        await preload(ctx, setTitle('m2'));
      });
      check('(main-interleave) later-registered main preload wins', title === 'm2', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (sandbox-interleave) two preloads in the SAME sandbox.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('s1'), 'iso');
        await preload(ctx, setTitle('s2'), 'iso');
      });
      check('(sandbox-interleave) later-registered same-sandbox preload wins', title === 's2', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (page-after) init scripts (both realms) still run before
    // the page's own script, which writes 'page' last.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, setTitle('main'));
        await preload(ctx, setTitle('sbx'), 'iso');
      }, '/page-script');
      check('(page-after) page script beats every init script', title === 'page', `title=${JSON.stringify(title)}`);
      await page.close();
    }

    // (realm) a sandbox preload's global is invisible in main —
    // the "sandbox" scripts really ran in a sandbox realm.
    {
      const { page, title } = await runCase(async (ctx) => {
        await preload(ctx, "() => { window.__sbxMarker = 1; document.title = 'sbx'; }", 'iso');
      });
      const marker = await page.evaluate(() => typeof window.__sbxMarker);
      check('(realm) sandbox preload global invisible in main',
        title === 'sbx' && marker === 'undefined', `title=${JSON.stringify(title)} marker=${JSON.stringify(marker)}`);
      await page.close();
    }

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[puppeteer-run-scripts-order-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
