// Gate 2 (M48): raw-WebSocket CDP smoke for `Element.innerText`
// (getter + setter) + `Node.namespaceURI`.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a
// local fixture, then reads the same exact strings as Gate 1 via
// `Runtime.evaluate` (returnByValue) — the same calls a real
// automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-innertext.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).
//
// Fixture strings are hand-computed from the §1 rules in
// `docs/M48_PLAN.md` (the same fixture as Gate 1 and the Rust
// bindings test `crates/veyra-js/tests/inner_text.rs`).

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
  '<!doctype html><title>Veyra innerText Fixture</title>' +
  '<style>#hidden { display: none; } #vis { visibility: hidden; } ' +
  '#pre { white-space: pre; } #preline { white-space: pre-line; }</style>' +
  '<body style="margin:0">' +
  '<h1 id="h">Example Domain</h1>' +
  '<p id="p1">Hello world</p>' +
  '<div id="paras"><p>a</p><p>b</p></div>' +
  '<div id="nested"><div>one<div>two</div></div><span>three</span></div>' +
  '<div id="inline">Hello <b>bold</b> and <span>span</span> world</div>' +
  '<div id="brs">a<br>b<br><br>c</div>' +
  '<div id="hidden">Hidden text</div>' +
  '<div id="vis">Invisible text</div>' +
  '<div id="pre">  a\n  b  </div>' +
  '<div id="preline">a   b\nc   d</div>' +
  '<div id="collapse">a   b\n  c</div>' +
  '<div id="imgwrap">see <img alt="hello"> now</div>' +
  '<textarea id="ta">line1\nline2</textarea>' +
  '<div id="ed">old</div>' +
  "<script>var x = 'script text';</script>" +
  '<style>#ed { color: red; }</style>' +
  '<svg id="svg1"><circle id="circ" /></svg>' +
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

  // 1. Paragraphs + nested blocks + inline (no break).
  assert(
    (await evalValue("document.getElementById('paras').innerText")) === 'a\nb',
    'paras innerText is "a\\nb"',
  );
  assert(
    (await evalValue("document.getElementById('nested').innerText")) ===
      'one\ntwo\nthree',
    'nested innerText',
  );
  assert(
    (await evalValue("document.getElementById('inline').innerText")) ===
      'Hello bold and span world',
    'inline innerText',
  );

  // 2. <br>, including a double break.
  assert(
    (await evalValue("document.getElementById('brs').innerText")) === 'a\nb\n\nc',
    'brs innerText',
  );

  // 3. display:none / visibility:hidden subtrees are empty.
  assert(
    (await evalValue("document.getElementById('hidden').innerText")) === '',
    'hidden innerText is ""',
  );
  assert(
    (await evalValue("document.getElementById('vis').innerText")) === '',
    'vis innerText is ""',
  );

  // 4. white-space modes.
  assert(
    (await evalValue("document.getElementById('pre').innerText")) === '  a\n  b  ',
    'pre innerText is verbatim',
  );
  assert(
    (await evalValue("document.getElementById('preline').innerText")) === 'a b\nc d',
    'preline innerText',
  );
  assert(
    (await evalValue("document.getElementById('collapse').innerText")) === 'a b c',
    'collapse innerText',
  );

  // 5. <img alt> + <textarea> default value.
  assert(
    (await evalValue("document.getElementById('imgwrap').innerText")) ===
      'see hello now',
    'imgwrap innerText',
  );
  assert(
    (await evalValue("document.getElementById('ta').innerText")) === 'line1\nline2',
    'textarea innerText',
  );

  // 6. Whole body (script/style subtrees excluded via the UA sheet).
  const expectedBody =
    'Example Domain\nHello world\na\nb\none\ntwo\nthree\n' +
    'Hello bold and span world\na\nb\n\nc\n  a\n  b  \n' +
    'a b\nc d\na b c\nsee hello now\nline1\nline2\nold';
  assert(
    (await evalValue('document.body.innerText')) === expectedBody,
    'body innerText',
  );

  // 7. namespaceURI: the XHTML URI for an HTML element, `null`
  // for the Document, the SVG URI for foreign elements.
  assert(
    (await evalValue("document.getElementById('h').namespaceURI")) ===
      'http://www.w3.org/1999/xhtml',
    'h namespaceURI is the XHTML URI',
  );
  assert(
    (await evalValue('document.namespaceURI')) === null,
    'document namespaceURI is null',
  );
  assert(
    (await evalValue("document.getElementById('svg1').namespaceURI")) ===
      'http://www.w3.org/2000/svg',
    'svg namespaceURI is the SVG URI',
  );

  // 8. Setter round-trip: `innerText = 'x\ny'` writes `x<br>y`
  // and reads back `"x\ny"`.
  assert(
    (await evalValue(
      "(function(){ const el = document.getElementById('ed'); el.innerText = 'x\\ny'; return el.innerHTML; })()",
    )) === 'x<br>y',
    'setter writes x<br>y',
  );
  assert(
    (await evalValue("document.getElementById('ed').innerText")) === 'x\ny',
    'setter read-back is "x\\ny"',
  );

  console.log(JSON.stringify({ ok: true, bodyChars: expectedBody.length }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(`exception: ${e && e.message ? e.message : e}`);
}
