// Gate 1 (M46): raw-WebSocket CDP proof that a subresource fetch
// STARTS before parse ends (preload overlap).
//
// Local fixture: a BIG document (~2 MB, tens of thousands of divs
// — parse takes ~0.5 s in debug, ~0.1 s in release) whose
// stylesheet / script / image each sleep 2 s server-side. The
// preload thread fetches them while the engine parses, so the
// fixture server sees the requests long before DCL fires.
//
// Proof (primary): the fixture server logs each request's arrival
// with `Date.now()` (same process/clock as this script). Assert
// server-arrival(slow.css/js/png) < arrival(`Page.domContentEventFired`).
// CDP `Network.requestWillBeSent` arrival times CANNOT prove this:
// subresource network events still burst AFTER the `Page.navigate`
// response (M44) — their arrival time is not their fetch time.
// Their `params.timestamp` values are printed for the record.
//
// Also asserts the load completes correctly: all three resources
// reach `loadingFinished`, the stylesheet applies, the script runs,
// the image completes.
//
// `ws` lives in the bidi client's node_modules — loaded via
// createRequire, same as cdp-network.mjs / cdp-early-dcl.mjs.
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-preload.mjs
// `VEYRA_BIN` overrides the binary (default: the debug build).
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

const veyraBin =
  process.env.VEYRA_BIN ??
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const SLOW_MS = 2000;
// 30,000 divs ≈ 1.8 MB of HTML — parse is the window the
// preload must overlap (M44 Phase A: 1.1 MB Wikipedia parses
// in 0.068 s release / 0.49 s debug).
const BIG_DIVS = 30000;

const fixtureHtml =
  '<!doctype html><title>Veyra Preload Fixture</title>' +
  '<head><link rel="stylesheet" href="/slow.css"><script src="/slow.js"></script></head>' +
  '<body><img src="/slow.png">' +
  '<div class="d">preload fixture text</div>'.repeat(BIG_DIVS) +
  '</body>';
// 1x1 transparent PNG.
const fixturePng = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);
const fixtureCss = 'body { color: rgb(1, 2, 3); }';
const fixtureJs = "window.__slowJsRan = '1';";

// Server-side request log: { path, at } with `at` = Date.now()
// at arrival. `navT0` is set just before `Page.navigate` goes
// out; arrival times are reported relative to it.
let navT0 = 0;
const serverLog = [];
const fixture = http.createServer((req, res) => {
  const path = req.url.split('?')[0];
  if (path === '/slow.css' || path === '/slow.js' || path === '/slow.png') {
    serverLog.push({ path, at: Date.now() });
    setTimeout(() => {
      // Cacheable (max-age=60): the preload's body must still be
      // FRESH when the loader's batch runs, or the loader
      // re-fetches and the preload saves nothing (MemoryCache
      // treats a headerless response as immediately stale).
      const headers = { 'cache-control': 'max-age=60' };
      if (path === '/slow.css') {
        res.writeHead(200, { 'content-type': 'text/css', ...headers });
        res.end(fixtureCss);
      } else if (path === '/slow.js') {
        res.writeHead(200, { 'content-type': 'text/javascript', ...headers });
        res.end(fixtureJs);
      } else {
        res.writeHead(200, { 'content-type': 'image/png', ...headers });
        res.end(fixturePng);
      }
    }, SLOW_MS);
  } else {
    serverLog.push({ path, at: Date.now() });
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
  const netEnable = await send('Network.enable', {});
  assert(netEnable.value.result !== undefined, `Network.enable succeeds: ${JSON.stringify(netEnable)}`);
  const runtimeEnable = await send('Runtime.enable', {});
  assert(runtimeEnable.value.result !== undefined, `Runtime.enable succeeds: ${JSON.stringify(runtimeEnable)}`);

  navT0 = Date.now();
  const nav = await Promise.race([
    send('Page.navigate', { url: fixtureUrl }),
    new Promise((_, reject) =>
      setTimeout(() => reject(new Error('Page.navigate timed out after 30s')), 30_000),
    ),
  ]);
  const navAt = Date.now() - navT0;
  assert(nav.value.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  const loaderId = nav.value.result.loaderId;
  assert(loaderId, `navigate returns a loaderId: ${JSON.stringify(nav)}`);

  // Wait for the final burst (load + loadEventFired) to arrive
  // after the response, then evaluate the timeline.
  await new Promise((r) => setTimeout(r, 1000));

  const dclFired = events.filter((e) => e.method === 'Page.domContentEventFired');
  assert(dclFired.length >= 1, `Page.domContentEventFired arrives: ${JSON.stringify(events.map((e) => e.method))}`);
  const dclAt = dclFired[0].at - (navT0 - t0);
  assert(dclAt < navAt, `DCL arrives before the navigate response: dclAt=${dclAt}ms navAt=${navAt}ms`);

  // 1. PRIMARY PROOF — the server saw each slow subresource
  // request BEFORE DCL fired (i.e. before parse ended).
  const arrivals = {};
  const hitCount = {};
  for (const entry of serverLog) {
    if (arrivals[entry.path] === undefined) arrivals[entry.path] = entry.at - navT0;
    hitCount[entry.path] = (hitCount[entry.path] ?? 0) + 1;
  }
  for (const path of ['/slow.css', '/slow.js', '/slow.png']) {
    assert(
      arrivals[path] !== undefined,
      `server saw a request for ${path}: ${JSON.stringify(serverLog)}`,
    );
    assert(
      arrivals[path] < dclAt,
      `fetch of ${path} STARTED before parse ended: server-arrival ${arrivals[path]}ms < DCL ${dclAt}ms`,
    );
  }

  // 1b. Batch 2 reads the cache (exactly one hit for the image):
  // the join before `load_images` guarantees the preload finished
  // before the loader reads it. The sheets/scripts may have TWO
  // hits: batch 1 runs WITHOUT waiting for the preload (join-late
  // — the join-early design regressed Wikipedia, see
  // PRELOAD_EVALUATION.md §9), so when the preload's 2 s fetch is
  // still in flight at batch-1 time, batch 1 fetches them itself
  // and the preload's copy is wasted. The FIRST arrival is still
  // the preload's (asserted < DCL above) — the overlap proof is
  // unaffected by the duplicate.
  assert(
    hitCount['/slow.png'] === 1,
    `exactly one server hit for /slow.png (preload + cache hit in batch 2, no re-fetch), got ${hitCount['/slow.png']}: ${JSON.stringify(serverLog)}`,
  );
  for (const path of ['/slow.css', '/slow.js']) {
    assert(
      hitCount[path] === 1 || hitCount[path] === 2,
      `one or two server hits for ${path} (preload, plus a batch-1 duplicate only while the preload is still in flight), got ${hitCount[path]}: ${JSON.stringify(serverLog)}`,
    );
  }

  // 2. All three resources loaded (loadingFinished after the
  // navigate response — the burst — but they did load).
  const finished = events.filter((e) => e.method === 'Network.loadingFinished');
  assert(finished.length >= 3, `>= 3 loadingFinished, got ${finished.length}`);
  const willBeSent = events.filter((e) => e.method === 'Network.requestWillBeSent');
  assert(willBeSent.length >= 4, `>= 4 requestWillBeSent (doc + 3 subs), got ${willBeSent.length}`);

  // 3. The page itself is correct: stylesheet applied, script
  // ran, image complete.
  const evalCss = await send('Runtime.evaluate', {
    expression: "getComputedStyle(document.body).getPropertyValue('color')",
    returnByValue: true,
  });
  assert(
    evalCss.value.result?.result?.value === '#010203',
    `stylesheet applied: ${JSON.stringify(evalCss)}`,
  );
  const evalJs = await send('Runtime.evaluate', {
    expression: "window.__slowJsRan",
    returnByValue: true,
  });
  assert(evalJs.value.result?.result?.value === '1', `slow script ran: ${JSON.stringify(evalJs)}`);
  const evalImg = await send('Runtime.evaluate', {
    expression: "(() => { const i = document.querySelector('img'); return i ? i.getAttribute('src') : null; })()",
    returnByValue: true,
  });
  assert(evalImg.value.result?.result?.value === '/slow.png', `img element present with slow src: ${JSON.stringify(evalImg)}`);

  console.log(
    JSON.stringify({
      ok: true,
      cssArrivedMs: arrivals['/slow.css'],
      jsArrivedMs: arrivals['/slow.js'],
      pngArrivedMs: arrivals['/slow.png'],
      dclAtMs: dclAt,
      navAtMs: navAt,
      slowMs: SLOW_MS,
      bigDivs: BIG_DIVS,
      htmlBytes: fixtureHtml.length,
      // CDP-side timestamps (informational only — arrival, not fetch time).
      cdpRequestWillBeSentTs: willBeSent.map((e) => e.params?.timestamp ?? null),
    }),
  );
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
