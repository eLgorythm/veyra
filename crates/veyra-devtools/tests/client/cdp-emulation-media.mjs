// Gate (testgaps T-18, CDP-only): `Emulation.setEmulatedMedia`
// + `Emulation.setFocusEmulationEnabled` acceptance matrix.
// CDP-only: the check drives `Emulation.*` directly and asserts
// the numeric CDP code (-32602) on the error arms, which
// Playwright's CDPSession.send discards (M150 lesson).
//
// The arms exist (`veyra-devtools/src/server.rs:4795`
// setEmulatedMedia, `:4778` setFocusEmulationEnabled;
// `INVALID_PARAMS = -32602`, `protocol.rs:19`). The matrix is
// taken from the CODE, not the arm comments — where they
// disagree the code wins: `prefers-reduced-motion` accepts
// `reduce` / `no-preference` (the comment says error, the code
// accepts); `forced-colors` accepts only `none`; `prefers-
// contrast` accepts only `no-preference`; unknown features with
// a non-empty value error. Media `''` / `screen` are ok, `print`
// and anything else error.
//
// Assertions (table-driven): each `setEmulatedMedia` case
// either returns a result or an error with code -32602;
// `setFocusEmulationEnabled` accepts any value and returns {}.
//
// `ws` lives in the bidi client's node_modules, loaded via
// createRequire. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-emulation-media.mjs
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
  '<!doctype html><html><head><title>Veyra Emulation Media Fixture</title></head>' +
  '<body style="margin:0">emulation fixture</body></html>';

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
  console.error(`[cdp-emulation-media] ${step} OK`);
};

// [label, setEmulatedMedia params, expectOk]
const MEDIA_CASES = [
  ['media empty string', { media: '' }, true],
  ['media screen', { media: 'screen' }, true],
  ['media print', { media: 'print' }, false],
  ['media braille', { media: 'braille' }, false],
  ['prefers-color-scheme dark', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] }, true],
  ['prefers-color-scheme light', { features: [{ name: 'prefers-color-scheme', value: 'light' }] }, true],
  ['prefers-color-scheme sepia', { features: [{ name: 'prefers-color-scheme', value: 'sepia' }] }, false],
  ['prefers-reduced-motion reduce', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] }, true],
  ['prefers-reduced-motion no-preference', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] }, true],
  ['prefers-reduced-motion fast', { features: [{ name: 'prefers-reduced-motion', value: 'fast' }] }, false],
  ['forced-colors none', { features: [{ name: 'forced-colors', value: 'none' }] }, true],
  ['forced-colors active', { features: [{ name: 'forced-colors', value: 'active' }] }, false],
  ['prefers-contrast no-preference', { features: [{ name: 'prefers-contrast', value: 'no-preference' }] }, true],
  ['prefers-contrast more', { features: [{ name: 'prefers-contrast', value: 'more' }] }, false],
  ['unknown feature', { features: [{ name: 'unknown-feature', value: 'x' }] }, false],
];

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

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  for (const [label, params, expectOk] of MEDIA_CASES) {
    const r = await send('Emulation.setEmulatedMedia', params);
    if (expectOk) {
      assert(
        r.result !== undefined,
        `setEmulatedMedia ${label}: expected ok, got ${JSON.stringify(r)}`,
      );
    } else {
      assert(
        r.error !== undefined && r.error.code === -32602,
        `setEmulatedMedia ${label}: expected INVALID_PARAMS (-32602), got ${JSON.stringify(r)}`,
      );
    }
    pass(`setEmulatedMedia ${label} -> ${expectOk ? 'ok' : '-32602'}`);
  }

  // setFocusEmulationEnabled accepts any value, returns {}.
  for (const enabled of [true, false]) {
    const r = await send('Emulation.setFocusEmulationEnabled', { enabled });
    assert(
      r.result !== undefined,
      `setFocusEmulationEnabled ${enabled}: expected ok, got ${JSON.stringify(r)}`,
    );
    pass(`setFocusEmulationEnabled ${enabled} -> ok`);
  }

  ws.close();
  console.log(JSON.stringify({ ok: true, passed }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
