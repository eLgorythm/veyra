// Gate 2 (M44): raw-WebSocket CDP smoke for EARLY DOMContentLoaded.
// Local fixture: HTML + a stylesheet that sleeps ~3 s server-side
// (+ a fast script). `Page.navigate` is sent over raw CDP and every
// event is collected with a timestamp. Assertions:
//   1. `Page.lifecycleEvent` with name `DOMContentLoaded` arrives
//      >= 1_000 ms BEFORE the `Page.navigate` response (early DCL:
//      the document parsed, the stylesheet still pending).
//   2. `Page.domContentEventFired` arrives too (Chrome sends both).
//   3. Exactly ONE `DOMContentLoaded` lifecycle event in total —
//      the final burst must NOT re-emit DCL (only `load` +
//      `loadEventFired`).
//   4. `Page.loadEventFired` arrives (after the navigate response).
//
// `ws` lives in the bidi client's node_modules — loaded via
// createRequire, same as cdp-network.mjs. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-early-dcl.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';

const require = createRequire(
  new URL(
    '../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json',
    import.meta.url,
  ),
);
const WebSocket = require('ws');

// M44: `VEYRA_BIN` overrides the binary (default: the debug
// build) so the same gate can check the release build too.
const veyraBin =
  process.env.VEYRA_BIN ??
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const SLOW_CSS_MS = 3000;

const fixtureHtml =
  '<!doctype html><title>Veyra Early DCL Fixture</title>' +
  '<head><link rel="stylesheet" href="/slow.css"><script src="/app.js"></script></head>' +
  '<body style="margin:0"><div id="t">EARLY-DCL-MARKER</div></body>';
const fixtureCss = 'body { color: rgb(1, 2, 3); }';
const fixtureJs = "document.title = 'early-dcl-js-ran';";

const fixture = http.createServer((req, res) => {
  if (req.url === '/slow.css') {
    // The slow stylesheet: the navigate response cannot return
    // until this arrives, but DCL must already have fired.
    setTimeout(() => {
      res.writeHead(200, { 'content-type': 'text/css' });
      res.end(fixtureCss);
    }, SLOW_CSS_MS);
  } else if (req.url === '/app.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(fixtureJs);
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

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

const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

const assert = (cond, message) => {
  if (!cond) fail(message);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  assert(page, 'a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  // Every event (a message with no `id`) is collected with its
  // arrival timestamp, relative to the navigate request.
  const t0 = Date.now();
  const events = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)({ value, at: Date.now() - t0 });
      pending.delete(value.id);
    } else if (value.id === undefined) {
      events.push({ method: value.method, params: value.params, at: Date.now() - t0 });
    }
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });

  const pageEnable = await send('Page.enable', {});
  assert(pageEnable.value.result !== undefined, `Page.enable succeeds: ${JSON.stringify(pageEnable)}`);
  const lifecycle = await send('Page.setLifecycleEventsEnabled', { enabled: true });
  assert(lifecycle.value.result !== undefined, `setLifecycleEventsEnabled succeeds: ${JSON.stringify(lifecycle)}`);

  // Reset the clock: navigate goes out now.
  const navT0 = Date.now();
  const nav = await send('Page.navigate', { url: fixtureUrl });
  const navAt = Date.now() - navT0;
  assert(nav.value.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  const loaderId = nav.value.result.loaderId;
  assert(loaderId, `navigate returns a loaderId: ${JSON.stringify(nav)}`);

  // Wait briefly for the final burst (load + loadEventFired) to
  // arrive after the response, then evaluate the timeline.
  await new Promise((r) => setTimeout(r, 1000));

  const dcls = events.filter(
    (e) => e.method === 'Page.lifecycleEvent' && e.params?.name === 'DOMContentLoaded',
  );
  const dclFired = events.filter((e) => e.method === 'Page.domContentEventFired');
  const loads = events.filter(
    (e) => e.method === 'Page.lifecycleEvent' && e.params?.name === 'load',
  );
  const loadFired = events.filter((e) => e.method === 'Page.loadEventFired');
  const navigated = events.filter((e) => e.method === 'Page.frameNavigated');

  // 1. DCL arrives >= 1 s before the navigate response.
  assert(dcls.length >= 1, `DOMContentLoaded lifecycle event arrives: ${JSON.stringify(events)}`);
  const dclAt = dcls[0].at - (navT0 - t0);
  assert(
    navAt - dclAt >= 1000,
    `DCL arrives >= 1s before the navigate response: dclAt=${dclAt}ms navAt=${navAt}ms (slow css ${SLOW_CSS_MS}ms)`,
  );
  // 2. domContentEventFired arrives too.
  assert(dclFired.length >= 1, `Page.domContentEventFired arrives: ${JSON.stringify(events)}`);
  // 3. Exactly one DCL — the final burst must not re-emit it.
  assert(
    dcls.length === 1,
    `exactly one DOMContentLoaded, got ${dcls.length}: ${JSON.stringify(dcls)}`,
  );
  // 4. load + loadEventFired arrive (after the response).
  assert(loads.length === 1, `one lifecycle load, got ${loads.length}`);
  assert(loadFired.length === 1, `one loadEventFired, got ${loadFired.length}`);
  assert(loadFired[0].at - (navT0 - t0) >= navAt, 'loadEventFired arrives after the navigate response');
  // 5. Exactly one frameNavigated, before the response AND
  // before the DCL event: the commit MUST precede DCL, or
  // Playwright wipes the DCL from `_firedLifecycleEvents`
  // (`frameCommittedNewDocumentNavigation` clears the set —
  // see LOAD_LATENCY_EVALUATION.md §9) and
  // `goto(waitUntil: 'domcontentloaded')` times out.
  assert(navigated.length === 1, `exactly one frameNavigated, got ${navigated.length}`);
  const navdAt = navigated[0].at - (navT0 - t0);
  assert(navdAt < navAt, `frameNavigated arrives before the navigate response: ${navdAt}ms vs ${navAt}ms`);
  assert(navdAt <= dclAt, `frameNavigated precedes DCL: ${navdAt}ms vs ${dclAt}ms`);
  assert(
    navigated[0].params?.frame?.url === fixtureUrl,
    `frameNavigated carries the final URL: ${JSON.stringify(navigated[0])}`,
  );
  assert(
    navigated[0].params?.frame?.loaderId === loaderId,
    `frameNavigated carries the navigate loaderId: ${JSON.stringify(navigated[0])}`,
  );

  console.log(
    JSON.stringify({
      ok: true,
      dclAtMs: dclAt,
      navAtMs: navAt,
      loadFiredAtMs: loadFired[0].at - (navT0 - t0),
      frameNavigatedAtMs: navdAt,
      slowCssMs: SLOW_CSS_MS,
    }),
  );
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
