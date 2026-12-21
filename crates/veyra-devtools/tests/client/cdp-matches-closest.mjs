// Gate 2 (M36): raw-WebSocket CDP smoke for `Element.matches` and
// `Element.closest`. Spawns `veyra devtools --port 0`, navigates the
// blank tab to a local fixture, then proves over raw CDP:
//   1. `matches` with a comma list + `[role=...]` + tag
//      (the exact selector strings Playwright's `retarget` uses).
//   2. `closest` walks up two levels and returns the nearest match;
//      `closest` returns `null` when nothing matches; `closest`
//      returns the element itself when it matches.
//   3. An invalid selector throws (exceptionDetails with a
//      SyntaxError) instead of returning a silent `false`.
//
// `ws` is NOT in this directory's node_modules (only playwright-core is)
// — it lives in the bidi client's node_modules, so it is loaded via
// createRequire with a path relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-matches-closest.mjs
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
  '<!doctype html><title>Veyra matches/closest Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><form id="form"><label id="lbl">Name <input id="name" type="text"></label>' +
  '<button id="btn" type="button">Go</button>' +
  '<div id="target" class="foo">hi</div></form>' +
  '<div id="rolediv" role="button">rb</div></div>' +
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
  const evalValue = async (expression, extra = {}) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, ...extra });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };
  const evalThrows = async (expression, needle) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    const details = r.result?.exceptionDetails;
    assert(details, `evaluate ${expression} throws, got ${JSON.stringify(r.result)}`);
    const text = JSON.stringify(details);
    assert(
      text.includes(needle),
      `evaluate ${expression} throws ${needle}, got ${text}`,
    );
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. `matches` — the exact `retarget` selector strings.
  assert(
    (await evalValue("document.getElementById('name').matches('input, textarea, select')")) === true,
    `input matches 'input, textarea, select'`,
  );
  assert(
    (await evalValue("document.getElementById('btn').matches('input, textarea, select')")) === false,
    `button does not match 'input, textarea, select'`,
  );
  assert(
    (await evalValue(
      "document.getElementById('btn').matches('button, [role=button], [role=checkbox], [role=radio]')",
    )) === true,
    `button matches the button/role list`,
  );
  assert(
    (await evalValue(
      "document.getElementById('rolediv').matches('button, [role=button], [role=checkbox], [role=radio]')",
    )) === true,
    `[role=button] div matches the button/role list`,
  );
  assert(
    (await evalValue(
      "document.getElementById('target').matches('a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]')",
    )) === false,
    `plain div does not match the follow-label list`,
  );
  assert(
    (await evalValue("document.getElementById('target').matches('DIV')")) === true,
    `tag match is case-insensitive`,
  );

  // 2. `closest` — self, two levels up, null.
  assert(
    (await evalValue(
      "document.getElementById('target').closest('div') === document.getElementById('target')",
    )) === true,
    `closest returns self when it matches`,
  );
  assert(
    (await evalValue(
      "document.getElementById('name').closest('label') === document.getElementById('lbl')",
    )) === true,
    `closest finds the enclosing label`,
  );
  assert(
    (await evalValue(
      "document.getElementById('name').closest('div') === document.getElementById('app')",
    )) === true,
    `closest walks up two levels to #app (label and form are not divs)`,
  );
  assert(
    (await evalValue("document.getElementById('target').closest('span')")) === null,
    `closest returns null when nothing matches`,
  );

  // 3. An invalid selector throws a SyntaxError, not a silent false.
  await evalThrows("document.getElementById('target').matches('div >>')", 'SyntaxError');
  await evalThrows("document.getElementById('target').closest('[')", 'SyntaxError');

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
