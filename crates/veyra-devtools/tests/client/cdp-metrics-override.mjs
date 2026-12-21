// Gate (testgaps T-07, CDP-only): `Emulation.setDeviceMetricsOverride`
// changes the viewport, read back via `Page.getLayoutMetrics` and
// a `100vw` element rect. CDP-only: the check drives `Emulation.*`
// directly, and the error arms assert the numeric CDP code
// (-32602), which Playwright's CDPSession.send discards
// (M150 lesson).
//
// The arm exists (`veyra-devtools/src/server.rs:4645` set, `:4690`
// clear) with the same parameter rules as T-06 (dsf must be 1 or
// absent; `mobile:true` errors; width 0 / height 0 clears to
// 800x600). `Page.getLayoutMetrics` exists (`:3148`; returns
// `layoutViewport` / `visualViewport` / `contentSize` with
// `clientWidth` / `clientHeight`).
//
// Assertions: default 800x600 (metrics + 100vw rect); override
// 400x300 (metrics + rect follow); clear (800x600 again); dsf 2
// and mobile:true are INVALID_PARAMS errors.
//
// `ws` lives in the bidi client's node_modules, loaded via
// createRequire. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-metrics-override.mjs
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
  '<!doctype html><html><head><title>Veyra Metrics Override Fixture</title></head>' +
  '<body style="margin:0"><div id="full" style="width:100vw;height:100px">full</div></body></html>';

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
  console.error(`[cdp-metrics-override] ${step} OK`);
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
    if (r.result.exceptionDetails) {
      fail(`evaluate threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result.result.value;
  };
  const layoutSize = async () => {
    const r = await send('Page.getLayoutMetrics', {});
    assert(r.result !== undefined, `Page.getLayoutMetrics succeeds: ${JSON.stringify(r)}`);
    const lv = r.result.layoutViewport;
    assert(lv !== undefined, `layoutViewport present: ${JSON.stringify(r.result)}`);
    return `${lv.clientWidth}x${lv.clientHeight}`;
  };
  const rectWidth = () =>
    evalValue(`document.getElementById('full').getBoundingClientRect().width`);
  const waitState = async (expectedSize, expectedRect, label) => {
    const deadline = Date.now() + 5000;
    let size;
    let rect;
    do {
      size = await layoutSize();
      rect = await rectWidth();
      if (size === expectedSize && rect === expectedRect) return;
      await new Promise((r) => setTimeout(r, 50));
    } while (Date.now() < deadline);
    fail(
      `${label}: expected layout ${expectedSize} + rect ${expectedRect}, ` +
        `last observed layout ${size} + rect ${rect}`,
    );
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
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

  // 1. Default viewport is 800x600.
  await waitState('800x600', 800, '1 default');
  pass('1 default 800x600 (metrics + 100vw rect)');

  // 2. Override to 400x300: metrics and rect follow.
  const set = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 300,
    deviceScaleFactor: 1,
  });
  assert(set.result !== undefined, `setDeviceMetricsOverride 400x300 succeeds: ${JSON.stringify(set)}`);
  await waitState('400x300', 400, '2 override');
  pass('2 override 400x300 (metrics + 100vw rect)');

  // 3. Clear: back to 800x600.
  const clear = await send('Emulation.clearDeviceMetricsOverride', {});
  assert(clear.result !== undefined, `clearDeviceMetricsOverride succeeds: ${JSON.stringify(clear)}`);
  await waitState('800x600', 800, '3 clear');
  pass('3 clear: back to 800x600');

  // 4. M215: deviceScaleFactor 2 is real DPR emulation.
  const dsf = await send('Emulation.setDeviceMetricsOverride', {
    width: 400,
    height: 300,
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
    height: 300,
    mobile: true,
  });
  assert(
    mobile.error !== undefined && mobile.error.code === -32602,
    `mobile:true is INVALID_PARAMS (-32602): ${JSON.stringify(mobile)}`,
  );
  pass('5 mobile:true errors -32602');

  ws.close();
  console.log(JSON.stringify({ ok: true, passed }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
