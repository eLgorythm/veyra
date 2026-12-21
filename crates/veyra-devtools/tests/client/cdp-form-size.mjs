// Gate 2 (M55): raw-WebSocket CDP smoke for intrinsic
// form-control size — the same surface as Gate 1 via
// `Runtime.evaluate` (boxes + `getComputedStyle().display`),
// plus an honest fill: `focus()` + `Input.dispatchKeyEvent`
// keyDown/keyUp per character (the same calls a real
// automation client makes — NOT a direct `.value` set).
// Spawns `veyra devtools --port 0`, navigates the blank tab to
// a local fixture.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-form-size.mjs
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

// ids in DOM order: inp, s10, s0, sabc, cb, rb, sub, sub2, res,
// cssw, ta, ta2, ta3, tah, b0, b1, sel, sel3, selm, hid.
const fixtureHtml =
  '<!doctype html><title>Veyra Form Size Fixture</title>' +
  '<body style="margin:0">' +
  '<input id="inp">' +
  '<input id="s10" size="10">' +
  '<input id="s0" size="0">' +
  '<input id="sabc" size="abc">' +
  '<input id="cb" type="checkbox">' +
  '<input id="rb" type="radio">' +
  '<input id="sub" type="submit" value="Go">' +
  '<input id="sub2" type="submit">' +
  '<input id="res" type="reset">' +
  '<input id="cssw" style="width:100px">' +
  '<textarea id="ta"></textarea>' +
  '<textarea id="ta2" cols="10" rows="3"></textarea>' +
  '<textarea id="ta3">hello</textarea>' +
  '<textarea id="tah" style="height:50px"></textarea>' +
  '<button id="b0"></button>' +
  '<button id="b1">Btn</button>' +
  '<select id="sel"><option>one</option><option>longer option text</option></select>' +
  '<select id="sel3" size="3"><option>one</option><option>longer option text</option></select>' +
  '<select id="selm" multiple><option>one</option><option>longer option text</option></select>' +
  '<input id="hid" type="hidden">' +
  "<script>window.__inputs = 0; document.getElementById('inp').addEventListener('input', () => { window.__inputs += 1; });</script>" +
  '</body>';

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
  // Wait for the fixture to be in the document (bounded poll —
  // the navigate reply does not guarantee the load finished).
  let ready = false;
  for (let i = 0; i < 25 && !ready; i++) {
    ready = (await evalValue("!!document.getElementById('inp')")) === true;
    if (!ready) await new Promise((r) => setTimeout(r, 200));
  }
  assert(ready, 'fixture #inp exists after navigate');

  // 1. Exact Veyra boxes + displays (ch = 8px, line-height =
  // 19.2px — M55 §0). Select width is the SUM of the option
  // widths (24 + 144 = 168); see Gate 0 note in layout.rs.
  const boxes = await evalValue(
    `(function(){ const ids = ['inp','s10','s0','sabc','cb','rb','sub','sub2','res','cssw','ta','ta2','ta3','tah','b0','b1','sel','sel3','selm','hid']; const out = {}; for (const id of ids) { const el = document.getElementById(id); const r = el.getBoundingClientRect(); out[id] = [r.width, r.height, window.getComputedStyle(el).display]; } return out; })()`,
  );
  const ch = 8;
  const lh = 19.2;
  const want = {
    inp: [20 * ch, lh, 'inline-block'],
    s10: [10 * ch, lh, 'inline-block'],
    s0: [20 * ch, lh, 'inline-block'],
    sabc: [20 * ch, lh, 'inline-block'],
    cb: [13, 13, 'inline-block'],
    rb: [13, 13, 'inline-block'],
    sub: [2 * ch, lh, 'inline-block'],
    sub2: [6 * ch, lh, 'inline-block'],
    res: [5 * ch, lh, 'inline-block'],
    cssw: [100, lh, 'inline-block'],
    ta: [20 * ch, 2 * lh, 'inline-block'],
    ta2: [10 * ch, 3 * lh, 'inline-block'],
    ta3: [20 * ch, 2 * lh, 'inline-block'],
    tah: [20 * ch, 50, 'inline-block'],
    b0: [2 * ch, lh, 'inline-block'],
    b1: [3 * ch, lh, 'inline-block'],
    sel: [168, lh, 'inline-block'],
    sel3: [168, 3 * lh, 'inline-block'],
    selm: [168, 4 * lh, 'inline-block'],
    hid: [0, 0, 'none'],
  };
  const approx = (a, b) => Math.abs(a - b) <= 0.05;
  for (const [id, [w, h, display]] of Object.entries(want)) {
    const got = boxes[id];
    assert(
      got !== undefined && approx(got[0], w) && approx(got[1], h) && got[2] === display,
      `#${id}: expected ${w}x${h} display=${display}, got ${JSON.stringify(got)}`,
    );
  }
  // Sane proportions: input wider than tall, textarea taller
  // than input, checkbox square.
  assert(boxes.inp[0] > boxes.inp[1], 'input is not wider than tall');
  assert(
    boxes.ta[1] > boxes.inp[1] && boxes.ta[0] === boxes.inp[0],
    'textarea is not taller than input at the same width',
  );
  assert(boxes.cb[0] === boxes.cb[1], 'checkbox is not square');

  // 2. Honest fill: focus + one keyDown/keyUp pair per
  // character with `text` — the keyDown inserts, the `input`
  // event fires per character. Setting `.value` directly
  // would not prove the typing path works.
  await evalValue("document.getElementById('inp').focus()");
  await evalValue("document.getElementById('inp').setSelectionRange(0, 0)");
  for (const c of 'Elfan') {
    const down = await send('Input.dispatchKeyEvent', {
      type: 'keyDown',
      key: c,
      code: `Key${c.toUpperCase()}`,
      text: c,
      windowsVirtualKeyCode: c.toUpperCase().charCodeAt(0),
    });
    assert(down.result !== undefined, `keyDown '${c}' succeeds: ${JSON.stringify(down)}`);
    const up = await send('Input.dispatchKeyEvent', {
      type: 'keyUp',
      key: c,
      code: `Key${c.toUpperCase()}`,
      windowsVirtualKeyCode: c.toUpperCase().charCodeAt(0),
    });
    assert(up.result !== undefined, `keyUp '${c}' succeeds: ${JSON.stringify(up)}`);
  }
  assert(
    (await evalValue("document.getElementById('inp').value")) === 'Elfan',
    `value is Elfan after typing, got ${JSON.stringify(await evalValue("document.getElementById('inp').value"))}`,
  );
  assert(
    (await evalValue('window.__inputs')) === 5,
    `5 input events fired (one per char), got ${await evalValue('window.__inputs')}`,
  );

  console.log(JSON.stringify({ ok: true, steps: 2 }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(`exception: ${e && e.message ? e.message : e}`);
}
