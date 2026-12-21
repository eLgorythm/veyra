// Gate 2 (M52): raw-WebSocket CDP smoke for navigation history.
// Spawns `veyra devtools --port 0`, navigates the blank tab
// through fixture pages A/B/C, then checks, via raw CDP:
// `Page.getNavigationHistory` shape (`currentIndex`, entries
// with `id`/`url`/`title`), `Page.navigateToHistoryEntry` to
// the middle entry (title + body change), unknown entry id ->
// -32602, and the Tier 2 `Page.goBack` / `Page.goForward`
// round-trip (including -32602 at both ends).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-history.mjs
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

const pageHtml = (marker) =>
  `<html><head><title>Page ${marker}</title></head><body>` +
  `<div id="m">${marker}</div>` +
  `<script>document.getElementById('m').textContent = '${marker}-js';</script>` +
  `</body></html>`;

const fixture = http.createServer((req, res) => {
  const marker = (req.url || '/').slice(1, 2).toUpperCase();
  if (!['A', 'B', 'C'].includes(marker)) {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('<html><body>not found</body></html>');
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml(marker));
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

  const history = async () => {
    const reply = await send('Page.getNavigationHistory', {});
    assert(
      reply.result !== undefined,
      `Page.getNavigationHistory succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result;
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);

  // 1. Navigate A, B, C; history.length is 4 (blank + A + B + C).
  for (const marker of ['a', 'b', 'c']) {
    const nav = await send('Page.navigate', { url: `${origin}/${marker}` });
    assert(nav.result !== undefined, `Page.navigate /${marker} succeeds: ${JSON.stringify(nav)}`);
  }
  assert((await evalValue('document.title')) === 'Page C', 'title is Page C');
  assert((await evalValue('history.length')) === 4, 'history.length is 4');

  // 2. getNavigationHistory shape.
  const h1 = await history();
  assert(h1.currentIndex === 3, `currentIndex is 3, got ${JSON.stringify(h1)}`);
  assert(h1.entries.length === 4, `4 entries, got ${JSON.stringify(h1)}`);
  assert(
    JSON.stringify(h1.entries.map((e) => e.id)) === '[0,1,2,3]',
    `entry ids are 0..3, got ${JSON.stringify(h1)}`,
  );
  assert(h1.entries[0].url === 'about:blank', `entry 0 is about:blank: ${JSON.stringify(h1)}`);
  assert(h1.entries[1].url === `${origin}/a`, `entry 1 url: ${JSON.stringify(h1)}`);
  assert(h1.entries[2].title === 'Page B', `entry 2 title: ${JSON.stringify(h1)}`);
  assert(h1.entries[3].title === 'Page C', `entry 3 title: ${JSON.stringify(h1)}`);
  assert(
    h1.entries.every((e) => e.transitionType === 'link'),
    `transitionType is "link": ${JSON.stringify(h1)}`,
  );

  // 3. navigateToHistoryEntry to the middle entry (B): title +
  // body change, reply carries frameId + loaderId.
  const navB = await send('Page.navigateToHistoryEntry', { entryId: 2 });
  assert(
    navB.result !== undefined && typeof navB.result.frameId === 'string'
      && typeof navB.result.loaderId === 'string',
    `navigateToHistoryEntry replies frameId+loaderId: ${JSON.stringify(navB)}`,
  );
  assert((await evalValue('document.title')) === 'Page B', 'title is Page B after entry 2');
  assert(
    (await evalValue("document.getElementById('m').textContent")) === 'B-js',
    'body marker is B-js after entry 2',
  );
  const h2 = await history();
  assert(h2.currentIndex === 2, `currentIndex is 2 after traversal: ${JSON.stringify(h2)}`);

  // 4. Unknown entry id -> -32602.
  const bad = await send('Page.navigateToHistoryEntry', { entryId: 99 });
  assert(
    bad.error !== undefined && bad.error.code === -32602,
    `unknown entry id is -32602: ${JSON.stringify(bad)}`,
  );
  // The failed traversal moved nothing.
  assert((await evalValue('document.title')) === 'Page B', 'still on B after bad entry');
  assert((await history()).currentIndex === 2, 'currentIndex still 2 after bad entry');

  // 5. Tier 2 Page.goBack / Page.goForward round-trip: B -> A
  // -> blank (goBack at first -> -32602) -> A -> B -> C
  // (goForward at last -> -32602).
  const backA = await send('Page.goBack', {});
  assert(backA.result !== undefined, `Page.goBack succeeds: ${JSON.stringify(backA)}`);
  assert((await evalValue('document.title')) === 'Page A', 'goBack lands on A');
  const backBlank = await send('Page.goBack', {});
  assert(backBlank.result !== undefined, `Page.goBack to blank succeeds: ${JSON.stringify(backBlank)}`);
  assert((await evalValue('document.title')) === '', 'goBack lands on blank');
  const backNone = await send('Page.goBack', {});
  assert(
    backNone.error !== undefined && backNone.error.code === -32602,
    `goBack at first entry is -32602: ${JSON.stringify(backNone)}`,
  );
  const fwdA = await send('Page.goForward', {});
  assert(fwdA.result !== undefined, `Page.goForward succeeds: ${JSON.stringify(fwdA)}`);
  assert((await evalValue('document.title')) === 'Page A', 'goForward lands on A');
  await send('Page.goForward', {});
  assert((await evalValue('document.title')) === 'Page B', 'goForward lands on B');
  await send('Page.goForward', {});
  assert((await evalValue('document.title')) === 'Page C', 'goForward lands on C');
  const fwdNone = await send('Page.goForward', {});
  assert(
    fwdNone.error !== undefined && fwdNone.error.code === -32602,
    `goForward at last entry is -32602: ${JSON.stringify(fwdNone)}`,
  );

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  console.log(JSON.stringify({ ok: true, steps: 5 }));
} catch (e) {
  fail(`unexpected error: ${e && e.stack ? e.stack : e}`);
}
