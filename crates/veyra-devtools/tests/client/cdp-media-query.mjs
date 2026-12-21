// Gate (testgaps T-06, CDP-only): `@media` re-evaluates when
// `Emulation.setDeviceMetricsOverride` changes the viewport.
// CDP-only: the check drives `Emulation.*` directly, and the
// error arms assert the numeric CDP code (-32602), which
// Playwright's CDPSession.send discards (M150 lesson).
//
// The arm exists (`veyra-devtools/src/server.rs:4645` set, `:4690`
// clear): width/height are required; `deviceScaleFactor` must be
// 1 or absent; `mobile:true` errors; width 0 / height 0 clears
// back to the engine default 800x600. Media queries re-evaluate
// at resize (M12 comment).
//
// Assertions: at 800x600 the (max-width: 500px) rule does NOT
// match; at 400x600 it DOES; after clear it does NOT again;
// dsf 2 and mobile:true are INVALID_PARAMS errors; width 0 /
// height 0 clears to 800x600.
//
// `ws` lives in the bidi client's node_modules, loaded via
// createRequire. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-media-query.mjs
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
  '<!doctype html><html><head><title>Veyra Media Query Fixture</title>' +
  '<style>' +
  '#box { color: blue; }' +
  '@media (max-width: 500px) { #box { color: red; } }' +
  '</style></head>' +
  '<body style="margin:0"><div id="box">box</div></body></html>';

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

let passed = 0;
const pass = (step) => {
  passed += 1;
  console.error(`[cdp-media-query] ${step} OK`);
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
    const r = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
    });
    assert(r.result !== undefined, `Runtime.evaluate succeeds: ${JSON.stringify(r)}`);
    assert(
      r.result.result?.type !== 'undefined' || r.result.result !== undefined,
      `evaluate returned a value: ${JSON.stringify(r.result)}`,
    );
    if (r.result.exceptionDetails) {
      fail(`evaluate threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result.result.value;
  };
  const colorOf = () =>
    evalValue(`getComputedStyle(document.getElementById('box')).getPropertyValue('color')`);
  const waitColor = async (expected, label) => {
    const deadline = Date.now() + 5000;
    let last;
    do {
      last = await colorOf();
      if (last === expected) return;
      await new Promise((r) => setTimeout(r, 50));
    } while (Date.now() < deadline);
    fail(`${label}: expected color ${expected}, last observed ${last}`);
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  // Wait for the document to load before reading styles.
  const loaded = await new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), 5000);
    ws.on('message', (data) => {
      const v = JSON.parse(data.toString());
      if (v.method === 'Page.loadEventFired') {
        clearTimeout(timer);
        resolve(true);
      }
    });
  });
  assert(loaded, 'Page.loadEventFired arrived');

  // 1. Default 800x600: the (max-width: 500px) rule does not match.
  await waitColor('#0000ff', '1 default 800x600');
  pass('1 default 800x600: media query does not match');

  // 2. Override to 400x600: the rule matches.
  const set400 = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 600,
    deviceScaleFactor: 1,
  });
  assert(set400.result !== undefined, `setDeviceMetricsOverride 400x600 succeeds: ${JSON.stringify(set400)}`);
  await waitColor('#ff0000', '2 override 400x600');
  pass('2 override 400x600: media query matches');

  // 3. Clear: back to 800x600, rule stops matching.
  const clear = await send('Emulation.clearDeviceMetricsOverride', {});
  assert(clear.result !== undefined, `clearDeviceMetricsOverride succeeds: ${JSON.stringify(clear)}`);
  await waitColor('#0000ff', '3 clear');
  pass('3 clear: back to 800x600, media query stops matching');

  // 4. M215: deviceScaleFactor 2 is real DPR emulation.
  const dsf = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 600,
    deviceScaleFactor: 2,
  });
  assert(
    dsf.result !== undefined,
    `dsf 2 accepted (M215): ${JSON.stringify(dsf)}`,
  );
  pass('4 deviceScaleFactor 2 accepted (M215 DPR)');

  // 5. mobile:true is INVALID_PARAMS.
  const mobile = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 600,
    mobile: true,
  });
  assert(
    mobile.error !== undefined && mobile.error.code === -32602,
    `mobile:true is INVALID_PARAMS (-32602): ${JSON.stringify(mobile)}`,
  );
  pass('5 mobile:true errors -32602');

  // 6. width 0 / height 0 clears back to 800x600. Set a narrow
  // viewport first so "ignored" (stays red) is distinguishable
  // from "cleared to 800x600" (blue).
  const narrow = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 600,
    deviceScaleFactor: 1,
  });
  assert(narrow.result !== undefined, `narrow 400x600 succeeds: ${JSON.stringify(narrow)}`);
  await waitColor('#ff0000', '6a narrow again');
  const zero = await send('Emulation.setDeviceMetricsOverride', {
    width: 0,
    height: 0,
    deviceScaleFactor: 1,
  });
  assert(zero.result !== undefined, `width 0 / height 0 succeeds: ${JSON.stringify(zero)}`);
  await waitColor('#0000ff', '6 width 0 / height 0');
  pass('6 width 0 / height 0 clears to 800x600');

  ws.close();
  console.log(JSON.stringify({ ok: true, passed }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
