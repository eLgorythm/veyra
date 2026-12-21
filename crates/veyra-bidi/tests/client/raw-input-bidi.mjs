// Gate 2 (M67): raw BiDi — `input.performActions` /
// `input.releaseActions` (the PRIMARY gate for spec shapes).
//
// Phases: (A) result shapes: performActions -> {} and
// releaseActions -> {}; (B) validation errors: missing
// `context`, unknown context -> `no such browsing context`;
// missing `actions`, unknown source type, unknown action type,
// duplicate source id, pointerDown button 5, pointerMove
// without `x`, keyDown without `value`, unknown PUA `\uE0FF`
// -> `invalid argument`; (C) wheel -> success (M88, the
// wheel scrolls for real; the scroll itself is proven by
// Gate 1 `puppeteer-scroll-bidi.mjs` group 6 — this page is
// short, so nothing moves here) and element origin ->
// `unsupported operation` (both only after the whole call
// validated — a malformed wheel is `invalid argument`); (D) two sources in one call both
// dispatch (tick order: a key source types into the focused
// input while a pointer source clicks the button); (E) pause
// duration is honored (elapsed >= duration); (F) click count:
// two rapid downs on the same spot -> second click `detail` 2
// + `dblclick` fires; (G) `pointer`-origin move is relative
// to the last position; (H) release undo: hold Shift via
// keyDown, releaseActions, then keyDown 'a' -> shiftKey false;
// (I) `input.setFiles` implemented since M195 -> bogus sharedId
//     gives `no such element`.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-input-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const PAGE_HTML = `<!DOCTYPE html><html><head><title>Input page</title></head><body style="margin:0">
<div><button id="btn" type="button">Click me</button></div>
<div><input type="text" id="txt" value=""></div>
<script>
window.__log = [];
window.__keys = [];
window.__clicks = 0;
window.__dblclicks = 0;
window.__lastDetail = 0;
window.__lastMove = null;
window.addEventListener('mousemove', (e) => { window.__lastMove = [e.clientX, e.clientY]; });
const btn = document.getElementById('btn');
btn.addEventListener('mousedown', (e) => window.__log.push('mousedown:' + e.button + ':' + e.buttons));
btn.addEventListener('mouseup', (e) => window.__log.push('mouseup:' + e.button + ':' + e.buttons));
btn.addEventListener('click', (e) => { window.__clicks += 1; window.__lastDetail = e.detail; window.__log.push('click:' + e.detail); });
btn.addEventListener('dblclick', () => { window.__dblclicks += 1; });
const txt = document.getElementById('txt');
txt.addEventListener('keydown', (e) => window.__keys.push(e.key + '/' + e.code + '/' + e.shiftKey));
</script>
</body></html>`;

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.error(`[raw-input-bidi] ${name} OK`);
  else {
    failures++;
    console.error(`FAIL ${name}: ${extra}`);
  }
}
function eq(actual, expected, name, extra = '') {
  ok(actual === expected, name, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}${extra ? ` (${extra})` : ''}`);
}
function fail(message) {
  console.error(`Error: ${message}`);
  process.exit(1);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(PAGE_HTML);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });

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
    ws.onerror = () => reject(new Error('WebSocket connect failed'));
    setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10000);
  });

  function call(method, params = {}) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
      pending.set(id, (reply) => {
        clearTimeout(timeout);
        resolve(reply);
      });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  function expectSuccess(reply, method) {
    if (reply.type !== 'success') {
      throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  function expectError(reply, method, code) {
    if (reply.type !== 'error') {
      throw new Error(`${method} should have failed with ${code}, got: ${JSON.stringify(reply)}`);
    }
    if (reply.error !== code) {
      throw new Error(`${method} error is ${JSON.stringify(reply.error)}, expected ${code}: ${JSON.stringify(reply)}`);
    }
    return reply;
  }

  try {
    const sn = await call('session.new', { capabilities: {} });
    expectSuccess(sn, 'session.new');
    const created = expectSuccess(await call('browsingContext.create', { type: 'tab' }), 'browsingContext.create');
    const ctx = created.context;
    const nav = await call('browsingContext.navigate', { context: ctx, url: `${origin}/` });
    expectSuccess(nav, 'browsingContext.navigate');

    const evaljs = async (expression) => {
      const r = expectSuccess(
        await call('script.evaluate', { target: { context: ctx }, expression, awaitPromise: false }),
        `evaluate ${expression}`,
      );
      return r.result.value;
    };
    const perform = (params) => call('input.performActions', params);
    const release = (params) => call('input.releaseActions', params);

    // --- Phase A: result shapes.
    const rA = expectSuccess(
      await perform({ context: ctx, actions: [{ type: 'none', id: '__noop', actions: [{ type: 'pause', duration: 0 }] }] }),
      'A-performActions empty pause',
    );
    eq(JSON.stringify(rA), '{}', 'A-performActions returns {}');
    const rA2 = expectSuccess(await release({ context: ctx }), 'A-releaseActions empty');
    eq(JSON.stringify(rA2), '{}', 'A-releaseActions returns {}');

    // --- Phase B: validation errors.
    expectError(await perform({ actions: [] }), 'B-missing context', 'no such browsing context');
    expectError(await perform({ context: '99999', actions: [] }), 'B-unknown context', 'no such browsing context');
    expectError(await perform({ context: ctx }), 'B-missing actions', 'invalid argument');
    expectError(
      await perform({ context: ctx, actions: [{ type: 'teleport', id: 't', actions: [] }] }),
      'B-unknown source type',
      'invalid argument',
    );
    expectError(
      await perform({ context: ctx, actions: [{ type: 'key', id: 'k', actions: [{ type: 'explode' }] }] }),
      'B-unknown action type',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [
          { type: 'key', id: 'k', actions: [] },
          { type: 'key', id: 'k', actions: [] },
        ],
      }),
      'B-duplicate source id',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [{ type: 'pointer', id: 'm', actions: [{ type: 'pointerDown', button: 5 }] }],
      }),
      'B-pointerDown button 5',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [{ type: 'pointer', id: 'm', actions: [{ type: 'pointerMove', y: 5 }] }],
      }),
      'B-pointerMove without x',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [{ type: 'key', id: 'k', actions: [{ type: 'keyDown' }] }],
      }),
      'B-keyDown without value',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [{ type: 'key', id: 'k', actions: [{ type: 'keyDown', value: '\uE0FF' }] }],
      }),
      'B-unknown PUA',
      'invalid argument',
    );

    // --- Phase C: unsupported (well-formed only) — except the
    // wheel, which is real since M88: it succeeds, and on this
    // short page nothing moves.
    expectSuccess(
      await perform({
        context: ctx,
        actions: [{ type: 'wheel', id: 'w', actions: [{ type: 'scroll', x: 0, y: 0, deltaX: 0, deltaY: 100 }] }],
      }),
      'C-wheel',
    );
    if ((await evaljs('window.scrollY')) !== 0) {
      throw new Error(`C-wheel scrolled a short page, scrollY=${await evaljs('window.scrollY')}`);
    }
    // Malformed wheel beats unsupported.
    expectError(
      await perform({
        context: ctx,
        actions: [{ type: 'wheel', id: 'w', actions: [{ type: 'scroll', x: 0, y: 0, deltaY: 100 }] }],
      }),
      'C-malformed wheel is invalid argument',
      'invalid argument',
    );
    expectError(
      await perform({
        context: ctx,
        actions: [
          {
            type: 'pointer',
            id: 'm',
            actions: [{ type: 'pointerMove', x: 1, y: 2, origin: { type: 'element', element: { sharedId: '1' } } }],
          },
        ],
      }),
      'C-element origin',
      'unsupported operation',
    );

    // --- Phase D: two sources in one call both dispatch.
    const btnCenter = await evaljs(
      `(() => { const r = document.getElementById('btn').getBoundingClientRect(); return r.x + r.width / 2 + ',' + (r.y + r.height / 2); })()`,
    );
    const [bx, by] = btnCenter.split(',').map(Number);
    await evaljs(`document.getElementById('txt').focus()`);
    const rD = await perform({
      context: ctx,
      actions: [
        {
          type: 'key',
          id: 'k',
          actions: [
            { type: 'keyDown', value: 'x' },
            { type: 'keyUp', value: 'x' },
          ],
        },
        {
          type: 'pointer',
          id: 'm',
          actions: [
            { type: 'pointerMove', x: bx, y: by },
            { type: 'pointerDown', button: 0 },
            { type: 'pointerUp', button: 0 },
          ],
        },
      ],
    });
    expectSuccess(rD, 'D-two sources');
    eq(await evaljs(`document.getElementById('txt').value`), 'x', 'D-key source typed x');
    eq(await evaljs(`window.__clicks`), 1, 'D-pointer source clicked the button');

    // --- Phase E: pause duration honored.
    const t0 = Date.now();
    expectSuccess(
      await perform({
        context: ctx,
        actions: [{ type: 'none', id: 'n', actions: [{ type: 'pause', duration: 300 }] }],
      }),
      'E-pause',
    );
    ok(Date.now() - t0 >= 300, 'E-pause slept at least 300ms', `elapsed=${Date.now() - t0}`);

    // --- Phase F: click count (two rapid downs, same spot).
    // The server's click count is stateful across calls, so
    // the 600ms pause first lets the double-click window
    // expire — otherwise Phase D's click would continue the
    // count (detail 3, a second dblclick).
    expectSuccess(
      await perform({
        context: ctx,
        actions: [{ type: 'none', id: 'n', actions: [{ type: 'pause', duration: 600 }] }],
      }),
      'F-expire the double-click window',
    );
    await evaljs(`window.__clicks = 0; window.__dblclicks = 0; window.__lastDetail = 0;`);
    expectSuccess(
      await perform({
        context: ctx,
        actions: [
          {
            type: 'pointer',
            id: 'm',
            actions: [
              { type: 'pointerMove', x: bx, y: by },
              { type: 'pointerDown', button: 0 },
              { type: 'pointerUp', button: 0 },
              { type: 'pointerDown', button: 0 },
              { type: 'pointerUp', button: 0 },
            ],
          },
        ],
      }),
      'F-two rapid clicks',
    );
    eq(await evaljs(`window.__clicks`), 2, 'F-two clicks counted');
    eq(await evaljs(`window.__lastDetail`), 2, 'F-second click has detail 2');
    eq(await evaljs(`window.__dblclicks`), 1, 'F-dblclick fired once');

    // --- Phase G: pointer-origin move is relative. The points
    // stay inside the button: a move outside the document
    // content hits nothing (element_from_point is None) and
    // dispatches no event at all.
    await evaljs(`window.__lastMove = null;`);
    expectSuccess(
      await perform({
        context: ctx,
        actions: [
          {
            type: 'pointer',
            id: 'm',
            actions: [
              { type: 'pointerMove', x: bx, y: by },
              { type: 'pointerMove', x: 5, y: 2, origin: 'pointer' },
            ],
          },
        ],
      }),
      'G-pointer origin',
    );
    // One-ULP float tolerance: the event coordinates round-trip
    // through the layout's f32, so the last bit may differ from
    // the JS-side sum — compare numerically, not by string.
    const lastMove = await evaljs(`window.__lastMove.join(',')`);
    const [mx, my] = lastMove.split(',').map(Number);
    ok(
      Math.abs(mx - (bx + 5)) < 0.001 && Math.abs(my - (by + 2)) < 0.001,
      'G-relative move landed at button centre + (5,2)',
      `got ${lastMove}, expected ${bx + 5},${by + 2}`,
    );

    // --- Phase H: release undo (hold Shift, release, type).
    await evaljs(`document.getElementById('txt').focus(); window.__keys = [];`);
    expectSuccess(
      await perform({
        context: ctx,
        actions: [{ type: 'key', id: 'k', actions: [{ type: 'keyDown', value: '\uE008' }] }],
      }),
      'H-hold Shift',
    );
    expectSuccess(await release({ context: ctx }), 'H-releaseActions');
    // The hold itself recorded a Shift keydown — reset the log
    // after the release so only the post-release key is seen.
    await evaljs(`window.__keys = [];`);
    expectSuccess(
      await perform({
        context: ctx,
        actions: [
          {
            type: 'key',
            id: 'k',
            actions: [
              { type: 'keyDown', value: 'a' },
              { type: 'keyUp', value: 'a' },
            ],
          },
        ],
      }),
      'H-type a after release',
    );
    eq(await evaljs(`window.__keys.join(',')`), 'a/KeyA/false', 'H-after releaseActions shiftKey is false');

    // --- Phase I: input.setFiles implemented (M195); bogus
    // sharedId -> no such element.
    const rI = await call('input.setFiles', { context: ctx, element: { sharedId: '1' }, files: [] });
    expectError(rI, 'I-input.setFiles', 'no such element');

    if (failures > 0) {
      fail(`${failures} assertion(s) failed`);
    }
    console.error('[raw-input-bidi] ALL STEPS OK');
  } finally {
    ws.close();
    server.kill('SIGTERM');
    fixture.close();
  }
}

main().catch((e) => {
  console.error(e && e.stack ? e.stack : e);
  process.exit(1);
});
