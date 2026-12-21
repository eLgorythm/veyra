// Gate 1 (M88): raw-WebSocket CDP — scrolling, Tier 1.
// Spawns `veyra devtools --port 0`, navigates the blank tab to
// a local fixture, then proves over raw CDP:
//   (1) presence (5);
//   (2) container scroll (6);
//   (3) rects move (2);
//   (4) scrollIntoView (5);
//   (5) window scroll (4, incl. getLayoutMetrics offsetY);
//   (6) wheel (1);
//   (7) DOM.scrollIntoViewIfNeeded (3).
//
// The fixture server (127.0.0.1, no live sites) serves one page
// with a 200x200 overflow:auto container (#vbox, inner 200x1000,
// #deep below the fold), a horizontal 200px container (#hbox,
// inner 600x20), and a 2000px tail making the document tall.
//
// NOTE: this gate does NOT use Playwright's
// `page.context().newCDPSession(page)` — that call needs
// `Target.attachToBrowserTarget`, which Veyra does not
// implement (a pre-existing gap, out of M88 scope). The raw
// WebSocket path is the `cdp-input-mouse.mjs` pattern.
//
// Groups 6 and 7 reset the document scroll to 0 first: the
// wheel hit-tests in viewport coordinates, so a scrolled
// document would put the container off-viewport.
//
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-scroll.mjs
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

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Scroll Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="vbox" style="width:200px;height:200px;overflow:auto">' +
  '<div style="height:550px"></div>' +
  '<div id="deep" style="height:50px">Deep</div>' +
  // The 400px tail below #deep makes centering reachable:
  // #deep's centre (content y 575) centres at scrollTop 475,
  // inside the [0, 800] range (content 1000 − clip 200).
  '<div style="height:400px"></div>' +
  '</div>' +
  '<div id="hbox" style="width:200px;height:100px;overflow:auto">' +
  '<div id="wide" style="width:600px;height:20px">Wide</div>' +
  '</div>' +
  '<div style="height:2000px"></div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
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

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(`${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-scroll] ${step} OK`);
};
const ok = (cond, step) => {
  if (!cond) fail(step);
  console.error(`[cdp-scroll] ${step} OK`);
};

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
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    }
    // Events are ignored here.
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
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };

  const enable = await send('Page.enable', {});
  if (enable.result === undefined) fail(`Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  if (nav.result === undefined) fail(`Page.navigate succeeds: ${JSON.stringify(nav)}`);
  // Navigation is async; poll until the fixture's elements exist.
  for (let i = 0; i < 100; i++) {
    const ready = await evalValue("typeof document !== 'undefined' && !!document.getElementById('vbox')");
    if (ready) break;
    await new Promise((r) => setTimeout(r, 100));
    if (i === 99) fail('fixture did not load in 10s');
  }

  // (1) presence.
  const presence = await evalValue(`[
    typeof window.scrollTo,
    typeof window.scrollBy,
    typeof window.scroll,
    typeof Element.prototype.scrollIntoView,
    document.scrollingElement === document.documentElement,
  ]`);
  eq(presence[0], 'function', 'typeof window.scrollTo');
  eq(presence[1], 'function', 'typeof window.scrollBy');
  eq(presence[2], 'function', 'typeof window.scroll');
  eq(presence[3], 'function', 'typeof Element.prototype.scrollIntoView');
  eq(presence[4], true, 'document.scrollingElement === documentElement');

  // (2) container scroll.
  const container = await evalValue(`(() => {
    const v = document.getElementById('vbox');
    const h = document.getElementById('hbox');
    const out = [v.scrollHeight, v.scrollWidth];
    v.scrollTop = 100;
    out.push(v.scrollTop);
    v.scrollTop = 9999;
    out.push(v.scrollTop);
    out.push(h.scrollWidth);
    h.scrollLeft = 9999;
    out.push(h.scrollLeft);
    v.scrollTop = 0;
    h.scrollLeft = 0;
    return out;
  })()`);
  eq(container[0], 1000, 'vbox scrollHeight 1000');
  eq(container[1], 200, 'vbox scrollWidth 200');
  eq(container[2], 100, 'vbox scrollTop = 100 reads back 100');
  eq(container[3], 800, 'vbox scrollTop = 9999 clamps to 800');
  eq(container[4], 600, 'hbox scrollWidth 600');
  eq(container[5], 400, 'hbox scrollLeft = 9999 clamps to 400');

  // (3) rects move with the container scroll.
  const rects = await evalValue(`(() => {
    const v = document.getElementById('vbox');
    const d = document.getElementById('deep');
    const before = d.getBoundingClientRect().y;
    v.scrollTop = 100;
    const after = d.getBoundingClientRect().y;
    const hit = document.elementFromPoint(100, 475);
    const out = [before - after, hit ? hit.id : null];
    v.scrollTop = 0;
    return out;
  })()`);
  eq(rects[0], 100, '#deep rect y decreases by exactly 100');
  eq(rects[1], 'deep', 'elementFromPoint at the new position finds #deep');

  // (4) scrollIntoView.
  const siv = await evalValue(`(() => {
    const v = document.getElementById('vbox');
    const d = document.getElementById('deep');
    const out = [];
    v.scrollTop = 0;
    d.scrollIntoView();
    const r = d.getBoundingClientRect();
    out.push(r.top >= 0, r.bottom <= 200, v.scrollTop);
    d.scrollIntoView({ block: 'center' });
    const r2 = d.getBoundingClientRect();
    out.push(Math.abs(r2.top + r2.height / 2 - 100) <= 1, v.scrollTop);
    v.scrollTop = 0;
    return out;
  })()`);
  ok(siv[0], 'scrollIntoView: rect top inside the container');
  ok(siv[1], 'scrollIntoView: rect bottom inside the container');
  eq(siv[2], 550, 'scrollIntoView: scrollTop 550 (start — the spec no-arg default)');
  ok(siv[3], 'scrollIntoView center: rect center ≈ container center ±1');
  eq(siv[4], 475, 'scrollIntoView center: scrollTop 475');

  // (5) window scroll.
  const win = await evalValue(`(() => {
    window.scrollTo(0, 500);
    const out = [window.scrollY, document.documentElement.scrollTop];
    window.scrollBy(0, 100);
    out.push(window.scrollY);
    return out;
  })()`);
  eq(win[0], 500, 'window.scrollTo(0, 500) → scrollY 500');
  eq(win[1], 500, 'documentElement.scrollTop 500');
  eq(win[2], 600, 'window.scrollBy(0, 100) → scrollY 600');
  const metrics = await send('Page.getLayoutMetrics', {});
  if (metrics.result === undefined) {
    fail(`getLayoutMetrics returns a result: ${JSON.stringify(metrics)}`);
  }
  eq(
    metrics.result.visualViewport.offsetY,
    600,
    'getLayoutMetrics visualViewport.offsetY 600',
  );

  // (6) wheel over the container (document scroll reset first
  // so the container is in the viewport).
  eq(
    await evalValue(`(() => {
      window.scrollTo(0, 0);
      document.getElementById('vbox').scrollTop = 0;
      return document.getElementById('vbox').scrollTop;
    })()`),
    0,
    'wheel: container reset to 0',
  );
  const wheel = await send('Input.dispatchMouseEvent', {
    type: 'mouseWheel',
    x: 100,
    y: 100,
    deltaY: 120,
  });
  if (wheel.result === undefined) {
    fail(`mouseWheel succeeds: ${JSON.stringify(wheel)}`);
  }
  eq(
    await evalValue("document.getElementById('vbox').scrollTop"),
    120,
    'wheel deltaY 120 → scrollTop 120',
  );

  // (7) DOM.scrollIntoViewIfNeeded is real.
  await evalValue(`(() => {
    window.scrollTo(0, 0);
    document.getElementById('vbox').scrollTop = 0;
    return 0;
  })()`);
  const doc = await send('DOM.getDocument', { depth: -1 });
  const findDeep = (node) => {
    if (node.nodeName === 'DIV' && Array.isArray(node.attributes)) {
      for (let i = 0; i + 1 < node.attributes.length; i += 2) {
        if (node.attributes[i] === 'id' && node.attributes[i + 1] === 'deep') return node;
      }
    }
    for (const child of node.children ?? []) {
      const found = findDeep(child);
      if (found) return found;
    }
    return null;
  };
  const deepNode = findDeep(doc.result?.root);
  ok(deepNode && deepNode.nodeId !== undefined, 'getDocument finds #deep');
  const scrolled = await send('DOM.scrollIntoViewIfNeeded', {
    nodeId: deepNode.nodeId,
  });
  ok(scrolled.result !== undefined, `scrollIntoViewIfNeeded succeeds: ${JSON.stringify(scrolled)}`);
  eq(
    await evalValue("document.getElementById('vbox').scrollTop"),
    400,
    'scrollIntoViewIfNeeded actually scrolled: scrollTop 400',
  );
  const detached = await send('Runtime.evaluate', {
    expression: "document.createElement('div')",
  });
  const detachedId = detached.result?.result?.objectId;
  ok(detachedId, 'detached node has an objectId');
  const detachedReply = await send('DOM.scrollIntoViewIfNeeded', {
    objectId: detachedId,
  });
  eq(
    detachedReply.error?.message,
    'Node is detached from document',
    'scrollIntoViewIfNeeded on a detached node errors with the exact string',
  );

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
