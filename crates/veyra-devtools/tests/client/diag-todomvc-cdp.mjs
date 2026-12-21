// Gate 1 (M89, diagnostic): TodoMVC non-mount diagnosis — React 19.2.5.
// Raw-WebSocket CDP on the proven `cdp-scroll.mjs` pattern
// (`Target.attachToBrowserTarget` is still unimplemented, so no
// Playwright `newCDPSession`).
//
// Runs H1–H5 in order and prints ONE JSON verdict line per
// hypothesis ({ hypothesis, verdict: "proven"|"eliminated"|
// "inconclusive"|"not-run", evidence }). Exit 0 when the run
// completes — the verdict is data, not a gate failure.
//
// Listeners (Runtime.consoleAPICalled / Runtime.exceptionThrown)
// are attached BEFORE any goto. H1 goes to the live example
// (todomvc.com is an allowed probe target, M71 precedent);
// H2/H3/H5 use a local 127.0.0.1 fixture server; H4 (only if
// H1–H3 are eliminated) serves the real app.bundle.js — fetched
// ONCE from the live site — from the fixture server.
//
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/diag-todomvc-cdp.mjs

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

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const LIVE_URL = 'https://todomvc.com/examples/react/dist';
const POLL_MS = 2000;
const POLL_ROUNDS = 30; // 60 s

// --- local fixtures -------------------------------------------------
const h2Html =
  '<!doctype html><html><head><title>H2 timer throw</title></head>' +
  '<body><div id="t">ok</div><script>' +
  "setTimeout(function () { document.getElementById('t').textContent = 'fired'; throw new Error('timer-boom'); }, 0);" +
  '</script></body></html>';

const h3Html =
  '<!doctype html><html><head><title>H3 external defer</title>' +
  '<script defer src="/marker.js"></script></head>' +
  '<body><div id="t"></div>' +
  "<script>document.getElementById('t').textContent += 'inline,';</script>" +
  '</body></html>';

const h5Html =
  '<!doctype html><html><head><title>H5 history surface</title></head>' +
  '<body><div id="t"></div><script>' +
  'var out = [];\n' +
  'try {\n' +
  "  out.push('href=' + window.location.href);\n" +
  "  window.addEventListener('popstate', function (e) { window.__pop = e.state; });\n" +
  "  history.pushState({ n: 1 }, '', '#/all');\n" +
  "  out.push('pushed');\n" +
  "  history.replaceState({ n: 2 }, '', '#/active');\n" +
  "  out.push('replaced');\n" +
  "  document.getElementById('t').textContent = out.join('|');\n" +
  '} catch (e) {\n' +
  "  document.getElementById('t').textContent = 'THREW:' + e.name + ':' + e.message;\n" +
  '}\n' +
  '</script></body></html>';

const h4Html =
  '<!doctype html><html><head><title>H4 local bundle</title>' +
  '<script defer src="/app.bundle.js"></script></head>' +
  '<body><section class="todoapp" id="root"></section>' +
  '<footer class="info"><p>local bundle fixture</p></footer>' +
  '</body></html>';

let bundleBytes = null; // fetched once, only if H4 runs
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/h2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h2Html);
    return;
  }
  if (url.pathname === '/h3') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h3Html);
    return;
  }
  if (url.pathname === '/marker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("document.getElementById('t').textContent += 'defer';");
    return;
  }
  if (url.pathname === '/h5') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h5Html);
    return;
  }
  if (url.pathname === '/h4') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(h4Html);
    return;
  }
  if (url.pathname === '/app.bundle.js' && bundleBytes) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(bundleBytes);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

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
const verdicts = [];
const verdict = (hypothesis, v, evidence) => {
  const line = { hypothesis, verdict: v, evidence };
  verdicts.push(line);
  console.log(JSON.stringify(line));
};
const cleanup = (code) => {
  server.kill('SIGTERM');
  fixture.close();
  process.exit(code);
};
const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  cleanup(1);
};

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

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) fail('a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  // Driver-visible errors, collected from BEFORE any goto.
  const pageErrors = [];
  const consoleErrors = [];
  const exceptionEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'Runtime.consoleAPICalled') {
      const args = (value.params?.args ?? []).map((a) => a.value ?? a.description ?? '');
      if (value.params?.type === 'error' && consoleErrors.length < 5) {
        consoleErrors.push(args.join(' '));
      }
    }
    if (value.method === 'Runtime.exceptionThrown') {
      exceptionEvents.push(
        value.params?.exceptionDetails?.text ??
          value.params?.exceptionDetails?.exception?.description ??
          'exceptionThrown',
      );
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
  const evalValue = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true });
    if (r.error) throw new Error(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      throw new Error(
        `evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`,
      );
    }
    return r.result?.result?.value;
  };
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  await send('Page.enable', {});
  await send('Runtime.enable', {});

  // --- H1: live example, properly waited for -----------------------
  const h1 = { gotoMs: null, completeMs: null, firstNonEmptyMs: null, polls: [] };
  let h1Mounted = false;
  let h1Error = null;
  try {
    const t0 = Date.now();
    const nav = await send('Page.navigate', { url: LIVE_URL });
    if (nav.result === undefined) throw new Error(`Page.navigate failed: ${JSON.stringify(nav)}`);
    h1.gotoMs = Date.now() - t0;
    // Poll readyState until complete (Veyra's DCL precedes
    // scripts, so domcontentloaded is NOT the wait point).
    let complete = false;
    for (let i = 0; i < 60; i++) {
      if ((await evalValue("document.readyState")) === 'complete') {
        complete = true;
        break;
      }
      await sleep(1000);
    }
    h1.completeMs = Date.now() - t0;
    if (!complete) throw new Error('readyState never reached complete in 60s');
    // Poll mount for 60 s.
    for (let i = 0; i < POLL_ROUNDS; i++) {
      const state = await evalValue(`(() => {
        const root = document.querySelector('.todoapp');
        const h1s = document.getElementsByTagName('h1').length;
        return [root ? root.children.length : -1, h1s, document.title];
      })()`);
      h1.polls.push({ atMs: Date.now() - t0, children: state[0], h1: state[1] });
      if (state[0] > 0 && state[1] > 0) {
        h1Mounted = true;
        if (h1.firstNonEmptyMs === null) h1.firstNonEmptyMs = Date.now() - t0;
        break;
      }
      await sleep(POLL_MS);
    }
  } catch (e) {
    h1Error = String(e?.message ?? e);
  }
  const h1Evidence = {
    ...h1,
    mounted: h1Mounted,
    pageErrors: pageErrors.slice(),
    consoleErrors: consoleErrors.slice(),
    exceptionEvents: exceptionEvents.slice(),
    error: h1Error,
  };
  if (h1Error) {
    verdict('H1', 'inconclusive', h1Evidence);
  } else if (h1Mounted) {
    verdict('H1', 'proven', h1Evidence);
  } else {
    verdict('H1', 'eliminated', h1Evidence);
  }

  // Snapshot the live-run errors for H2-live, then reset the
  // collectors for the local H2 test.
  const liveErrors = {
    pageErrors: pageErrors.slice(),
    consoleErrors: consoleErrors.slice(),
    exceptionEvents: exceptionEvents.slice(),
  };
  pageErrors.length = 0;
  consoleErrors.length = 0;
  exceptionEvents.length = 0;

  // --- H2: local timer throw — does a pageerror arrive? -----------
  // The timer writes 'fired' BEFORE throwing, so the verdict can
  // distinguish "fired and threw silently" (surfacing gap) from
  // "never fired" (timer-pump gap — a different finding).
  let h2Arrived = null;
  let h2Marker = null;
  let h2Retries = 0;
  try {
    let nav = await send('Page.navigate', { url: `${fixtureUrl}/h2` });
    if (nav.result === undefined) {
      h2Retries = 1;
      nav = await send('Page.navigate', { url: `${fixtureUrl}/h2` });
    }
    if (nav.result === undefined) throw new Error(`Page.navigate /h2 failed: ${JSON.stringify(nav)}`);
    await sleep(10_000);
    h2Marker = await evalValue("document.getElementById('t').textContent");
    h2Arrived = {
      pageErrors: pageErrors.slice(),
      consoleErrors: consoleErrors.slice(),
      exceptionEvents: exceptionEvents.slice(),
    };
  } catch (e) {
    h2Arrived = { error: String(e?.message ?? e) };
  }
  // The surfacing gap is PROVEN when the timer fired and threw
  // but no driver-visible error arrived (the engine records it —
  // see the engine-level H2 test in tests/todomvc.rs).
  if (h2Arrived?.error) {
    verdict('H2', 'inconclusive', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
  } else if (h2Marker !== 'fired') {
    verdict('H2', 'inconclusive', {
      local: h2Arrived,
      live: liveErrors,
      marker: h2Marker,
      note: 'timer callback never fired in 10s — timer-pump gap, not a surfacing gap',
      retries: h2Retries,
    });
  } else if (
    h2Arrived.pageErrors.length === 0 &&
    h2Arrived.consoleErrors.length === 0 &&
    h2Arrived.exceptionEvents.length === 0
  ) {
    verdict('H2', 'proven', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
  } else {
    verdict('H2', 'eliminated', { local: h2Arrived, live: liveErrors, marker: h2Marker, retries: h2Retries });
  }

  // --- H3: local external defer marker + order ---------------------
  // One navigate retry: the first CDP run hit a transient
  // SendRequest I/O error on this step (recorded in the eval).
  let h3Text = null;
  let h3Error = null;
  let h3Retries = 0;
  try {
    let nav = await send('Page.navigate', { url: `${fixtureUrl}/h3` });
    if (nav.result === undefined) {
      h3Retries = 1;
      nav = await send('Page.navigate', { url: `${fixtureUrl}/h3` });
    }
    if (nav.result === undefined) throw new Error(`Page.navigate /h3 failed: ${JSON.stringify(nav)}`);
    for (let i = 0; i < 30; i++) {
      h3Text = await evalValue("document.getElementById('t').textContent");
      if (h3Text === 'inline,defer') break;
      await sleep(1000);
    }
  } catch (e) {
    h3Error = String(e?.message ?? e);
  }
  if (h3Error) {
    verdict('H3', 'inconclusive', { text: h3Text, error: h3Error, retries: h3Retries });
  } else if (h3Text === 'inline,defer') {
    verdict('H3', 'eliminated', { text: h3Text, retries: h3Retries });
  } else {
    verdict('H3', 'proven', { text: h3Text, retries: h3Retries });
  }

  // --- H5: history surface HashRouter needs at mount ---------------
  let h5Text = null;
  let h5Error = null;
  try {
    const nav = await send('Page.navigate', { url: `${fixtureUrl}/h5` });
    if (nav.result === undefined) throw new Error(`Page.navigate /h5 failed: ${JSON.stringify(nav)}`);
    for (let i = 0; i < 10; i++) {
      h5Text = await evalValue("document.getElementById('t').textContent");
      if (h5Text) break;
      await sleep(500);
    }
  } catch (e) {
    h5Error = String(e?.message ?? e);
  }
  if (h5Error || !h5Text) {
    verdict('H5', 'inconclusive', { text: h5Text, error: h5Error });
  } else if (h5Text.startsWith('THREW:')) {
    verdict('H5', 'proven', { text: h5Text });
  } else {
    verdict('H5', 'eliminated', { text: h5Text });
  }

  // --- H4: only if H1 and H3 are eliminated as causes ------------
  // (H2's verdict is about error surfacing, not causation: a
  // proven H2 explains the silence, never the non-mount, so it
  // cannot gate H4. The plan's "H1–H3 eliminated" is read as
  // H1 + H3 eliminated, H2 settled either way — see eval §5.)
  const v = Object.fromEntries(verdicts.map((l) => [l.hypothesis, l.verdict]));
  if (v.H1 === 'eliminated' && v.H3 === 'eliminated') {
    try {
      const res = await fetch(`${LIVE_URL}/app.bundle.js`);
      if (!res.ok) throw new Error(`bundle fetch HTTP ${res.status}`);
      bundleBytes = Buffer.from(await res.arrayBuffer());
      pageErrors.length = 0;
      consoleErrors.length = 0;
      exceptionEvents.length = 0;
      const nav = await send('Page.navigate', { url: `${fixtureUrl}/h4` });
      if (nav.result === undefined) throw new Error(`Page.navigate /h4 failed: ${JSON.stringify(nav)}`);
      let mounted = false;
      let lastChildren = -1;
      for (let i = 0; i < POLL_ROUNDS; i++) {
        const state = await evalValue(`(() => {
          const root = document.querySelector('.todoapp');
          return [root ? root.children.length : -1, document.getElementsByTagName('h1').length];
        })()`);
        lastChildren = state[0];
        if (state[0] > 0 && state[1] > 0) {
          mounted = true;
          break;
        }
        await sleep(POLL_MS);
      }
      const ev = {
        bundleBytes: bundleBytes.length,
        mounted,
        lastChildren,
        pageErrors: pageErrors.slice(),
        consoleErrors: consoleErrors.slice(),
        exceptionEvents: exceptionEvents.slice(),
      };
      if (mounted) verdict('H4', 'eliminated', ev);
      else if (ev.pageErrors.length > 0 || ev.exceptionEvents.length > 0) {
        verdict('H4', 'proven', ev);
      } else verdict('H4', 'inconclusive', ev);
    } catch (e) {
      verdict('H4', 'inconclusive', { error: String(e?.message ?? e) });
    }
  } else {
    verdict('H4', 'not-run', {
      reason: 'runs only if H1 and H3 are eliminated as causes',
      verdicts: v,
    });
  }

  ws.close();
  console.log(JSON.stringify({ ok: true, verdicts: verdicts.map((l) => `${l.hypothesis}:${l.verdict}`) }));
  cleanup(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
