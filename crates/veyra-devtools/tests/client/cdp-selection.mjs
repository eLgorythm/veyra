// Gate 2 (M58): raw-WebSocket CDP — the selection /
// TreeWalker / DOMRect / Document surface. Same surface as
// Gate 1 (playwright-selection.mjs), but through raw CDP
// `Runtime.evaluate` + `Page.captureScreenshot`:
// `document instanceof Document`, `DOMRect` /
// `DOMRectReadOnly` (construction, derived edges, `toJSON`,
// `fromRect`), `getBoundingClientRect() instanceof DOMRect`,
// `document.createTreeWalker()` order + `NodeFilter` +
// REJECT/SKIP filters, the JS-driven selection round-trip
// (`selectNodeContents` + `addRange` → `toString()`), and a
// clipped `Page.captureScreenshot` (the capture path after
// the rect-wrapper change).
//
// `ws` lives in the bidi client's node_modules (see
// cdp-history.mjs). Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-selection.mjs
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
  '../../../../target/release/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  `<html><head><title>Selection</title></head><body>` +
  `<p id="p">Hello world</p>` +
  `<div id="box" style="width:100px;height:50px">x</div>` +
  `<div id="e" contenteditable="true"><span id="c">x</span></div><div id="n">plain</div>` +
  `<div id="root"><div id="x"><p id="y">deep</p></div><p id="z">last</p></div>` +
  `</body></html>`;

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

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
    const reply = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
    });
    assert(
      reply.result !== undefined && reply.result.exceptionDetails === undefined,
      `evaluate ${JSON.stringify(expression)} succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result.result.value;
  };

  const eq = (got, expected, step) => {
    assert(
      JSON.stringify(got) === JSON.stringify(expected),
      `${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`,
    );
    console.error(`[cdp-selection] ${step} OK`);
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: origin });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. Document global shape.
  eq(await evalValue('typeof Document'), 'function', '1 typeof Document');
  eq(await evalValue('document instanceof Document'), true, '1 document instanceof Document');
  eq(await evalValue('document instanceof Node'), true, '1 document instanceof Node');
  eq(await evalValue('document.constructor === HTMLDocument'), true, '1 document.constructor');
  eq(await evalValue('Document.prototype.constructor === Document'), true, '1 Document.prototype.constructor');
  eq(
    await evalValue(`(() => { try { new HTMLDocument(); return 'no-throw'; } catch (e) { return e.constructor.name + ':' + e.message; } })()`),
    'TypeError:Illegal constructor',
    '1 new HTMLDocument() throws (Document constructible M242)',
  );

  // 2. DOMRect: instanceof + numbers from the live layout,
  // construction + derived edges + toJSON + fromRect.
  eq(
    await evalValue(`(() => { const r = document.getElementById('box').getBoundingClientRect(); return r instanceof DOMRect && r instanceof DOMRectReadOnly && r.width === 100 && r.height === 50; })()`),
    true,
    '2 getBoundingClientRect instanceof DOMRect, 100x50',
  );
  eq(
    await evalValue(`(() => { const r = new DOMRect(1, 2, 3, 4); return r.x === 1 && r.top === 2 && r.right === 4 && r.bottom === 6 && r instanceof DOMRectReadOnly; })()`),
    true,
    '2 new DOMRect values + derived edges',
  );
  eq(
    await evalValue(`JSON.stringify(new DOMRect(1, 2, 3, 4).toJSON())`),
    '{"x":1,"y":2,"width":3,"height":4,"top":2,"right":4,"bottom":6,"left":1}',
    '2 toJSON stringifies like Chrome',
  );
  eq(
    await evalValue(`(() => { const r = DOMRect.fromRect({ x: 5, y: 6, width: 7, height: 8 }); return r instanceof DOMRect && r.x === 5 && r.bottom === 14; })()`),
    true,
    '2 DOMRect.fromRect',
  );
  eq(
    await evalValue(`(() => { const r = new DOMRectReadOnly(1, 2, 3, 4); r.x = 9; return r.x === 1 && r.right === 4; })()`),
    true,
    '2 DOMRectReadOnly fields stay read-only',
  );

  // 3. createTreeWalker: order + NodeFilter constants +
  // REJECT (subtree skipped) vs SKIP (subtree searched).
  eq(
    await evalValue(`(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()`),
    '["x","y","z"]',
    '3 walker SHOW_ELEMENT order',
  );
  eq(await evalValue('NodeFilter.SHOW_ELEMENT'), 1, '3 SHOW_ELEMENT is 1');
  eq(await evalValue('NodeFilter.SHOW_ALL'), 4294967295, '3 SHOW_ALL is 0xFFFFFFFF');
  eq(await evalValue('NodeFilter.FILTER_REJECT'), 2, '3 FILTER_REJECT is 2');
  eq(
    await evalValue(`(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, { acceptNode(n) { return n.id === 'x' ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT; } }); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()`),
    '["z"]',
    '3 REJECT skips the subtree',
  );
  eq(
    await evalValue(`(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, { acceptNode(n) { return n.id === 'x' ? NodeFilter.FILTER_SKIP : NodeFilter.FILTER_ACCEPT; } }); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()`),
    '["y","z"]',
    '3 SKIP searches the subtree',
  );

  // 4. JS-driven selection round-trip: selectNodeContents +
  // addRange, then the Selection reads back. The anchor is
  // the ELEMENT (selectNodeContents anchors on (p, 0) →
  // (p, childCount)) — not the first text node.
  eq(
    await evalValue(`(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('p')); window.getSelection().addRange(r); return window.getSelection().toString(); })()`),
    'Hello world',
    '4 selection text after addRange',
  );
  eq(await evalValue('window.getSelection().rangeCount'), 1, '4 rangeCount 1');
  eq(
    await evalValue(`window.getSelection().anchorNode === document.getElementById('p')`),
    true,
    '4 anchorNode is the paragraph element',
  );
  eq(await evalValue('window.getSelection().anchorOffset'), 0, '4 anchorOffset 0');
  eq(await evalValue('window.getSelection().focusOffset'), 1, '4 focusOffset 1');
  eq(
    await evalValue('window.getSelection() === document.getSelection()'),
    true,
    '4 window and document return the same Selection',
  );
  eq(
    await evalValue(`(() => { const s = window.getSelection(); s.removeAllRanges(); return s.rangeCount === 0 && s.toString() === '' && s.isCollapsed; })()`),
    true,
    '4 removeAllRanges clears the selection',
  );

  // 5. Clipped Page.captureScreenshot — the capture path
  // after the rect-wrapper change (same shape as
  // cdp-screenshot-clip.mjs).
  const shot = await send('Page.captureScreenshot', {
    format: 'png',
    clip: { x: 0, y: 0, width: 100, height: 100, scale: 1 },
  });
  assert(shot.result !== undefined, `clipped screenshot returns a result: ${JSON.stringify(shot)}`);
  const png = Buffer.from(shot.result.data, 'base64');
  assert(
    png.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])),
    'clipped screenshot is a PNG',
  );
  assert(png.length >= 1000, `clipped screenshot is non-trivial: ${png.length} bytes`);
  console.error(`[cdp-selection] 5 clipped screenshot OK (${png.length} bytes)`);

  // 6. isContentEditable: the flag itself + inheritance.
  eq(await evalValue(`document.getElementById('e').isContentEditable`), true, '6 contenteditable element true');
  eq(await evalValue(`document.getElementById('c').isContentEditable`), true, '6 plain child inherits true');
  eq(await evalValue(`document.getElementById('n').isContentEditable`), false, '6 plain div false');
  eq(await evalValue('document.body.isContentEditable'), false, '6 body false');

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  console.log(JSON.stringify({ ok: true, steps: 6 }));
} catch (e) {
  fail(e.message);
}
