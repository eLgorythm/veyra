// Gate 2 (M54): raw-WebSocket CDP smoke for the global
// `Element` / `HTMLElement` / `HTML*Element` constructors +
// `document.createRange()` / `Range` + `HTMLImageElement`
// bindings.
// Spawns `veyra devtools --port 0`, navigates the blank tab to
// a local fixture, then reads the same surface as Gate 1 via
// `Runtime.evaluate` (returnByValue) — the same calls a real
// automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-element.mjs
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

// 1×1 transparent PNG — the VALID RGBA one from the loader
// test (`loader.rs:1410`), NOT the `cdp-preload.mjs:57`
// fixture: that PNG is CORRUPT (its zlib stream fails the
// Adler-32 check and its IDAT CRC is wrong — confirmed with
// zlib + PIL), so it decodes to nothing and `complete` would
// read `true` with natural size 0 for the wrong reason.
// (The preload fixture itself is untouched: its gate only
// measures fetch timing, which does not depend on decode.)
const PNG_1X1_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

const fixtureHtml =
  '<!doctype html><title>Veyra Element Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><p id="para">Para One</p><p id="para2">Para Two</p>' +
  '<div id="hidden" style="display:none">Hidden</div>' +
  '<input id="inp" type="text" value="v0">' +
  '<textarea id="ta">ta0</textarea>' +
  `<img id="good" src="data:image/png;base64,${PNG_1X1_B64}">` +
  '<img id="broken" src="/missing.png">' +
  '<img id="nosrc"><img id="late">' +
  "<script>document.getElementById('late').src = '/missing2.png';</script>" +
  '</div></body>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/missing.png' || req.url === '/missing2.png') {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('nope');
    return;
  }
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

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. Globals / instanceof / prototype chain (same surface
  // as Gate 1, one JSON report per group).
  assert(
    JSON.stringify(
      await evalValue(
        "[typeof Element, typeof HTMLElement, typeof HTMLDivElement, typeof HTMLInputElement, typeof HTMLTextAreaElement, typeof HTMLImageElement, typeof HTMLUnknownElement, typeof Range]",
      ),
    ) === JSON.stringify(['function', 'function', 'function', 'function', 'function', 'function', 'function', 'function']),
    'globals are functions',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "[document.getElementById('para') instanceof HTMLParagraphElement, document.getElementById('para') instanceof HTMLElement, document.getElementById('para') instanceof Element, document.getElementById('para') instanceof Node, document.getElementById('inp') instanceof HTMLInputElement, document.getElementById('inp') instanceof HTMLTextAreaElement, document.getElementById('good') instanceof HTMLImageElement, document.createElement('weirdtag') instanceof HTMLUnknownElement, document instanceof Element]",
      ),
    ) === JSON.stringify([true, true, true, true, true, false, true, true, false]),
    'instanceof chain',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "[Object.getPrototypeOf(document.getElementById('para')) === HTMLParagraphElement.prototype, Object.getPrototypeOf(HTMLParagraphElement.prototype) === HTMLElement.prototype, Object.getPrototypeOf(HTMLElement.prototype) === Element.prototype, Object.getPrototypeOf(Element.prototype) === Node.prototype, HTMLParagraphElement.prototype.constructor === HTMLParagraphElement, Element.prototype.constructor === Element, Range.prototype.constructor === Range]",
      ),
    ) === JSON.stringify([true, true, true, true, true, true, true]),
    'prototype chain',
  );

  // 2. Illegal constructors throw; `new Range()` constructs.
  const illegal = await evalValue(
    "(function(){ const out = []; for (const src of ['new Element()', 'Element()', 'new HTMLDivElement()', 'new HTMLElement()']) { try { eval(src); out.push(null); } catch (e) { out.push(String(e).includes('Illegal constructor')); } } return out; })()",
  );
  assert(
    JSON.stringify(illegal) === JSON.stringify([true, true, true, true]),
    `Illegal constructor: ${JSON.stringify(illegal)}`,
  );
  assert(
    (await evalValue(
      "(function(){ const r = new Range(); return r instanceof Range && r.collapsed && r.startContainer === document; })()",
    )) === true,
    'new Range() constructs at the document root',
  );
  assert(
    (await evalValue(
      "(function(){ try { Range(); return 'no-throw'; } catch (e) { return String(e); } })()",
    )).includes('TypeError'),
    'plain Range() throws TypeError',
  );

  // 3. shadowRoot is null.
  assert(
    JSON.stringify(
      await evalValue(
        "[document.getElementById('para').shadowRoot, document.getElementById('inp').shadowRoot, document.getElementById('good').shadowRoot]",
      ),
    ) === JSON.stringify([null, null, null]),
    'shadowRoot is null',
  );

  // 4. Range rects: visible → parent rect, hidden → zeros,
  // collapsed → zeros; getClientRects is an array of one.
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); const a = r.getBoundingClientRect(); const b = document.getElementById('para').getBoundingClientRect(); return [a.width > 0, a.height > 0, a.x === b.x, a.y === b.y, a.width === b.width]; })()",
      ),
    ) === JSON.stringify([true, true, true, true, true]),
    'visible range rect is the parent rect',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const h = document.createRange(); h.selectNodeContents(document.getElementById('hidden')); const z = h.getBoundingClientRect(); return [z.width, z.height, z.x, z.y]; })()",
      ),
    ) === JSON.stringify([0, 0, 0, 0]),
    'hidden range rect is zeros',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "[document.getElementById('para').getClientRects().length, (function(){ const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.getClientRects().length; })(), document.getElementById('hidden').getClientRects().length]",
      ),
    ) === JSON.stringify([1, 1, 0]),
    'getClientRects lengths',
  );
  assert(
    (await evalValue(
      "(function(){ const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.toString(); })()",
    )) === 'Para One',
    'range toString is "Para One"',
  );

  // 5. img state.
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const g = document.getElementById('good'); return [g.complete, g.naturalWidth, g.naturalHeight]; })()",
      ),
    ) === JSON.stringify([true, 1, 1]),
    'good img is complete 1x1',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const b = document.getElementById('broken'); return [b.complete, b.naturalWidth, b.naturalHeight]; })()",
      ),
    ) === JSON.stringify([true, 0, 0]),
    'broken img is complete with natural size 0',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const n = document.getElementById('nosrc'); return [n.complete, n.naturalWidth, n.src]; })()",
      ),
    ) === JSON.stringify([true, 0, '']),
    'no-src img is complete, src is ""',
  );
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const l = document.getElementById('late'); return [l.complete, l.naturalWidth, l.src.endsWith('/missing2.png')]; })()",
      ),
    ) === JSON.stringify([true, 0, true]),
    'late-src img completes (broken, natural 0) once tasks run',
  );

  // 6. The M38 §3 deviation is closed: `div.value = x` is an
  // own property; `input.value` still goes through the model.
  assert(
    JSON.stringify(
      await evalValue(
        "(function(){ const div = document.getElementById('para'); div.value = 'x'; const input = document.getElementById('inp'); input.value = 'hello'; return [div.value, div.hasOwnProperty('value'), input.value, input.type]; })()",
      ),
    ) === JSON.stringify(['x', true, 'hello', 'text']),
    'div.value own property + input.value model',
  );

  console.log(JSON.stringify({ ok: true, steps: 6 }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(`exception: ${e && e.message ? e.message : e}`);
}
