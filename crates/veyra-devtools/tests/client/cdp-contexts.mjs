// Gate 2 (M42): raw-WebSocket CDP smoke for per-context
// cookies. Spawns `veyra devtools --port 0` and proves:
//   1. `Target.createBrowserContext` mints a `ctx-N` id.
//   2. A target created in that context, navigated to a
//      `/set` fixture, gets its cookie in `Storage.getCookies`
//      for THAT context — and the default context reads [].
//   3. `Storage.setCookies` with a `url` is visible in that
//      context only; the serialized cookie is host-only
//      (domain WITHOUT a leading dot) with the default path.
//   4. `Storage.setCookies` with `expires: 0` deletes.
//   5. `Target.createBrowserContext` with a non-empty
//      `proxyServer` errors honestly.
//   6. `Storage.getCookies` for an unknown context errors.
//   7. `Target.disposeBrowserContext` forgets the id:
//      `getCookies` errors afterwards and the id leaves
//      `getBrowserContexts`.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-contexts.mjs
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

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/set') {
    const c = url.searchParams.get('c') ?? '?';
    res.writeHead(200, {
      'content-type': 'text/html',
      'set-cookie': `session=${c}; Path=/`,
    });
    res.end(`<!doctype html><body>set ${c}</body>`);
  } else if (url.pathname === '/echo') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(req.headers.cookie ?? '(none)');
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><body>blank</body>');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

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

function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    ws.on('open', () => resolve(ws));
    ws.on('error', reject);
  });
}

// One CDP session: `send` resolves with the reply, events
// are collected (and ignored) in `events`.
function session(ws) {
  let id = 0;
  const pending = new Map();
  const events = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    } else if (value.id === undefined) {
      events.push(value);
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
  return { send, events };
}

async function evalValue(s, expr, awaitPromise = false) {
  const params = { expression: expr, returnByValue: true };
  if (awaitPromise) params.awaitPromise = true;
  const r = await s.send('Runtime.evaluate', params);
  assert(r.result !== undefined, `Runtime.evaluate(${expr}) succeeds: ${JSON.stringify(r)}`);
  return r.result.result.value;
}

async function getCookies(s, browserContextId) {
  const params = browserContextId === undefined ? {} : { browserContextId };
  const r = await s.send('Storage.getCookies', params);
  assert(r.result !== undefined, `Storage.getCookies(${browserContextId ?? 'default'}) succeeds: ${JSON.stringify(r)}`);
  return r.result.cookies;
}

try {
  const list0 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const browserEntry = list0.find((e) => e.type === 'browser');
  assert(browserEntry, 'a browser entry exists in /json/list');
  const wsBrowser = await connect(browserEntry.webSocketDebuggerUrl);
  const sBrowser = session(wsBrowser);

  // 1. createBrowserContext mints a ctx-N id.
  const created = await sBrowser.send('Target.createBrowserContext', {});
  assert(created.result !== undefined, `Target.createBrowserContext succeeds: ${JSON.stringify(created)}`);
  const ctx = created.result.browserContextId;
  assert(typeof ctx === 'string' && ctx.startsWith('ctx-'), `minted ctx-N id: ${ctx}`);
  console.error(`[cdp-contexts] createBrowserContext OK: ${ctx}`);

  // 2. A target in the context, navigated to /set, gets its
  // cookie in that context only.
  const target = await sBrowser.send('Target.createTarget', { url: 'about:blank', browserContextId: ctx });
  assert(target.result !== undefined, `Target.createTarget in ${ctx} succeeds: ${JSON.stringify(target)}`);
  const targetId = target.result.targetId;
  const list1 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list1.find((e) => e.id === targetId);
  assert(page, `the created target ${targetId} lists in /json/list`);
  const wsPage = await connect(page.webSocketDebuggerUrl);
  const sPage = session(wsPage);
  const nav = await sPage.send('Page.navigate', { url: `${fixtureUrl}/set?c=A` });
  assert(nav.result !== undefined, `Page.navigate to /set succeeds: ${JSON.stringify(nav)}`);
  const cookies = await getCookies(sBrowser, ctx);
  assert(cookies.length === 1, `one cookie in ${ctx}: ${JSON.stringify(cookies)}`);
  assert(cookies[0].name === 'session' && cookies[0].value === 'A', `cookie is session=A: ${JSON.stringify(cookies)}`);
  assert(cookies[0].domain === '127.0.0.1', `Set-Cookie without Domain is host-only (no leading dot): ${JSON.stringify(cookies)}`);
  assert(cookies[0].path === '/', `path is /: ${JSON.stringify(cookies)}`);
  assert(cookies[0].expires === -1 && cookies[0].session === true, `session cookie: ${JSON.stringify(cookies)}`);
  const defCookies = await getCookies(sBrowser, undefined);
  assert(defCookies.length === 0, `default context is empty: ${JSON.stringify(defCookies)}`);
  console.error('[cdp-contexts] navigate cookie isolation OK: ctx=[session=A] default=[]');

  // The page itself sees its cookie on the wire.
  const echo = await evalValue(sPage, "fetch('/echo').then(r => r.text())", true);
  assert(echo === 'session=A', `page fetch /echo reads session=A, got ${echo}`);

  // 3. setCookies with a `url` is visible in that context only.
  const set = await sBrowser.send('Storage.setCookies', {
    browserContextId: ctx,
    cookies: [{ name: 'seed', value: 'x', url: `${fixtureUrl}/` }],
  });
  assert(set.result !== undefined && set.result.success === true, `Storage.setCookies replies success: ${JSON.stringify(set)}`);
  const cookies2 = await getCookies(sBrowser, ctx);
  assert(cookies2.length === 2, `two cookies in ${ctx}: ${JSON.stringify(cookies2)}`);
  const seed = cookies2.find((c) => c.name === 'seed');
  assert(seed !== undefined, `seed cookie present: ${JSON.stringify(cookies2)}`);
  assert(seed.domain === '127.0.0.1', `url-derived cookie is host-only: ${JSON.stringify(seed)}`);
  assert(seed.path === '/', `url-derived path is the default path: ${JSON.stringify(seed)}`);
  const defCookies2 = await getCookies(sBrowser, undefined);
  assert(defCookies2.length === 0, `default still empty after setCookies in ${ctx}: ${JSON.stringify(defCookies2)}`);
  console.error('[cdp-contexts] setCookies (url) isolation OK');

  // 4. expires: 0 deletes.
  const del = await sBrowser.send('Storage.setCookies', {
    browserContextId: ctx,
    cookies: [{ name: 'seed', value: '', domain: '127.0.0.1', path: '/', expires: 0 }],
  });
  assert(del.result !== undefined && del.result.success === true, `expires: 0 setCookies replies success: ${JSON.stringify(del)}`);
  const cookies3 = await getCookies(sBrowser, ctx);
  assert(cookies3.length === 1 && cookies3[0].name === 'session', `expires: 0 deleted seed: ${JSON.stringify(cookies3)}`);
  console.error('[cdp-contexts] expires: 0 delete OK');

  // 5. A non-empty proxyServer is an honest error.
  const proxy = await sBrowser.send('Target.createBrowserContext', { proxyServer: 'http://127.0.0.1:1' });
  assert(proxy.error !== undefined, `proxy createBrowserContext errors: ${JSON.stringify(proxy)}`);
  assert(
    String(proxy.error.message).includes('proxyServer is not supported'),
    `proxy error message: ${JSON.stringify(proxy)}`,
  );
  console.error('[cdp-contexts] proxyServer error OK');

  // 6. getCookies for an unknown context errors.
  const unknown = await sBrowser.send('Storage.getCookies', { browserContextId: 'ctx-999' });
  assert(unknown.error !== undefined, `getCookies unknown context errors: ${JSON.stringify(unknown)}`);
  assert(
    String(unknown.error.message).includes('no such browser context'),
    `unknown-context error message: ${JSON.stringify(unknown)}`,
  );
  console.error('[cdp-contexts] unknown-context error OK');

  // 7. disposeBrowserContext forgets the id.
  const disposed = await sBrowser.send('Target.disposeBrowserContext', { browserContextId: ctx });
  assert(disposed.result !== undefined, `disposeBrowserContext succeeds: ${JSON.stringify(disposed)}`);
  const after = await sBrowser.send('Storage.getCookies', { browserContextId: ctx });
  assert(after.error !== undefined, `getCookies after dispose errors: ${JSON.stringify(after)}`);
  const listed = await sBrowser.send('Target.getBrowserContexts', {});
  assert(listed.result !== undefined, `getBrowserContexts succeeds: ${JSON.stringify(listed)}`);
  assert(
    !listed.result.browserContextIds.includes(ctx),
    `disposed ${ctx} leaves getBrowserContexts: ${JSON.stringify(listed)}`,
  );
  console.error('[cdp-contexts] disposeBrowserContext OK');

  console.log(JSON.stringify({ ok: true }));
  wsPage.close();
  wsBrowser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
