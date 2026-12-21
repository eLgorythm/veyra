// Gate 2 (M50): raw-WebSocket CDP smoke for request interception (Fetch
// domain). Spawns `veyra devtools --port 0`, drives the page target over
// its own WebSocket, and checks, with no Playwright in the loop:
//   a. `Fetch.enable` (catch-all + `handleAuthRequests: true`) -> {};
//   b. raw `Fetch.requestPaused` shape (requestId + request.url/method/
//      headers + frameId + resourceType + networkId) AND the ordering
//      the driver depends on: `Network.requestWillBeSent` arrived FIRST
//      for the same networkId (document + subresource);
//   c. `Fetch.continueRequest` (plain) lets the document load;
//   d. `Fetch.fulfillRequest` serves a script the server never sees
//      (hit counter 0);
//   e. `Fetch.failRequest` { errorReason: "Aborted" } -> a
//      `Network.loadingFailed` with `net::ERR_ABORTED`, page keeps loading;
//   f. `Network.setCacheDisabled` true/false + `Network.clearBrowserCache`
//      -> {};
//   g. unknown requestId -> -32602;
//   h. `Fetch.disable` -> no more pauses;
//   i. Response-stage pattern -> -32602 (honest error);
//   j. pattern filtering: only the matching URL pauses.
//
// `ws` lives in the bidi client's node_modules, loaded via createRequire
// (same as cdp-storage.mjs). Run from anywhere:
//   VEYRA_BIN=/path/to/veyra node crates/veyra-devtools/tests/client/cdp-intercept.mjs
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

const veyraBin =
  process.env.VEYRA_BIN ||
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const hits = new Map();
const count = (path) => hits.get(path) || 0;

const fixture = http.createServer((req, res) => {
  const path = req.url.split('?')[0];
  hits.set(path, (hits.get(path) || 0) + 1);
  if (path === '/app.js' || path === '/abort.js' || path === '/only-this.js' || path === '/other.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    if (path === '/app.js') res.end('window.__realApp = true;');
    else if (path === '/abort.js') res.end('window.__realAbort = true;');
    else if (path === '/only-this.js') res.end('window.__realOnly = true;');
    else res.end('window.__other = true;');
    return;
  }
  if (path === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/app.js"></script></body></html>');
    return;
  }
  if (path === '/page-abort') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body><script src="/abort.js"></script></body></html>');
    return;
  }
  if (path === '/page-filter') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(
      '<html><body><script src="/only-this.js"></script><script src="/other.js"></script></body></html>',
    );
    return;
  }
  if (path === '/plain') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<html><body>plain</body></html>');
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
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

const eq0 = (got, expected, step) => {
  if (got !== expected) fail(`${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  console.error(`[cdp-intercept] ${step} OK`);
};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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
  // Ordered event log (method + params) and the pauses seen.
  const log = [];
  const pauses = [];
  // The current step's pause rule: (params) => void. It answers every
  // pause (a pause left unanswered hangs the navigation). The default
  // rule continues everything.
  let pauseRule = (p) => {
    send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {});
  };
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method) {
      log.push({ method: value.method, params: value.params || {} });
      if (value.method === 'Fetch.requestPaused') {
        pauses.push(value.params);
        try {
          pauseRule(value.params);
        } catch (e) {
          console.error(`pause rule threw: ${e}`);
        }
      }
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
  const sendTimeout = (method, params, ms = 15000) =>
    Promise.race([
      send(method, params),
      sleep(ms).then(() => {
        throw new Error(
          `${method} timed out after ${ms}ms (a pause was probably left unanswered); log=${JSON.stringify(log.slice(-8))}`,
        );
      }),
    ]);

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

  const okResult = (reply, what) => {
    assert(
      reply.result !== undefined,
      `${what} succeeds: ${JSON.stringify(reply)}`,
    );
  };
  const errCode = (reply, code, what) => {
    assert(
      reply.error !== undefined && reply.error.code === code,
      `${what} fails with ${code}: ${JSON.stringify(reply)}`,
    );
  };

  await send('Page.enable', {});
  await send('Network.enable', {});

  // a. Fetch.enable, catch-all, handleAuthRequests accepted.
  {
    const r = await send('Fetch.enable', {
      handleAuthRequests: true,
      patterns: [{ urlPattern: '*', requestStage: 'Request' }],
    });
    okResult(r, 'a Fetch.enable');
    console.error('[cdp-intercept] a Fetch.enable OK');
  }

  // b/c/d. Navigate /page: document continued, /app.js fulfilled.
  // The pause rule fulfills the script and continues everything else.
  let loaderId;
  {
    log.length = 0;
    pauses.length = 0;
    pauseRule = (p) => {
      if (p.request.url.endsWith('/app.js')) {
        send('Fetch.fulfillRequest', {
          requestId: p.requestId,
          responseCode: 200,
          responseHeaders: [{ name: 'content-type', value: 'text/javascript' }],
          body: Buffer.from('window.__raw = 42;').toString('base64'),
        }).catch(() => {});
      } else {
        send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {});
      }
    };
    const nav = await sendTimeout('Page.navigate', { url: `${origin}/page` });
    okResult(nav, 'b Page.navigate /page');
    loaderId = nav.result.loaderId;
    assert(typeof loaderId === 'string' && loaderId.length > 0, 'b loaderId present');
    await sleep(300);

    // b. Ordering: willBeSent BEFORE requestPaused, same networkId.
    const idxWill = log.findIndex(
      (e) => e.method === 'Network.requestWillBeSent' && e.params.requestId === loaderId,
    );
    const idxPause = log.findIndex(
      (e) => e.method === 'Fetch.requestPaused' && e.params.networkId === loaderId,
    );
    assert(idxWill !== -1, `b document willBeSent present (log=${JSON.stringify(log.map((e) => e.method))})`);
    assert(idxPause !== -1, 'b document requestPaused present');
    assert(idxWill < idxPause, `b willBeSent (${idxWill}) before pause (${idxPause})`);
    console.error('[cdp-intercept] b document willBeSent-before-pause OK');

    const docPause = pauses.find((p) => p.networkId === loaderId);
    assert(docPause, 'b document pause recorded');
    assert(
      typeof docPause.requestId === 'string' && docPause.requestId.startsWith('intercept-'),
      `b pause requestId shape: ${JSON.stringify(docPause.requestId)}`,
    );
    assert(docPause.request.url === `${origin}/page`, `b pause url: ${docPause.request.url}`);
    assert(docPause.request.method === 'GET', `b pause method: ${docPause.request.method}`);
    assert(typeof docPause.frameId === 'string' && docPause.frameId.length > 0, 'b pause frameId');
    assert(docPause.resourceType === 'Document', `b pause resourceType: ${docPause.resourceType}`);
    assert(docPause.networkId === loaderId, 'b pause networkId is the loaderId');
    console.error('[cdp-intercept] b document pause shape OK');

    // Script pause: same ordering + shape, fulfilled body runs.
    const scriptWill = log.find(
      (e) =>
        e.method === 'Network.requestWillBeSent' &&
        e.params.request &&
        e.params.request.url.endsWith('/app.js'),
    );
    assert(scriptWill, 'b script willBeSent present');
    const scriptNetId = scriptWill.params.requestId;
    const scriptPause = pauses.find((p) => p.networkId === scriptNetId);
    assert(scriptPause, 'b script pause present');
    assert(scriptPause.resourceType === 'Script', `b script resourceType: ${scriptPause.resourceType}`);
    const idxScriptWill = log.indexOf(scriptWill);
    const idxScriptPause = log.findIndex(
      (e) => e.method === 'Fetch.requestPaused' && e.params.networkId === scriptNetId,
    );
    assert(idxScriptWill < idxScriptPause, 'b script willBeSent before pause');
    console.error('[cdp-intercept] b script willBeSent-before-pause + shape OK');

    eq0(await evalValue('window.__raw'), 42, 'd fulfilled script runs');
    assert(count('/app.js') === 0, `d server never hit for /app.js (hits=${count('/app.js')})`);
    console.error('[cdp-intercept] d fulfill: server never hit OK');
  }

  // e. Fail the script with "Aborted": loadingFailed net::ERR_ABORTED.
  {
    log.length = 0;
    pauses.length = 0;
    pauseRule = (p) => {
      if (p.request.url.endsWith('/abort.js')) {
        send('Fetch.failRequest', {
          requestId: p.requestId,
          errorReason: 'Aborted',
        }).catch(() => {});
      } else {
        send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {});
      }
    };
    const nav = await sendTimeout('Page.navigate', { url: `${origin}/page-abort` });
    okResult(nav, 'e Page.navigate /page-abort');
    await sleep(300);
    const scriptWill = log.find(
      (e) =>
        e.method === 'Network.requestWillBeSent' &&
        e.params.request &&
        e.params.request.url.endsWith('/abort.js'),
    );
    assert(scriptWill, 'e abort.js willBeSent present');
    const netId = scriptWill.params.requestId;
    const failed = log.find(
      (e) =>
        e.method === 'Network.loadingFailed' &&
        e.params.requestId === netId &&
        e.params.errorText === 'net::ERR_ABORTED',
    );
    assert(failed, `e loadingFailed net::ERR_ABORTED present (log=${JSON.stringify(log.filter((x) => x.method.includes('loading')).map((x) => x.params))})`);
    console.error('[cdp-intercept] e fail Aborted -> net::ERR_ABORTED OK');
    assert(count('/abort.js') === 0, 'e server never hit for aborted script');
    assert((await evalValue('1 + 1')) === 2, 'e page keeps loading after abort');
    console.error('[cdp-intercept] e page keeps loading OK');
  }

  // f. setCacheDisabled true/false + clearBrowserCache.
  {
    okResult(await send('Network.setCacheDisabled', { cacheDisabled: true }), 'f setCacheDisabled true');
    okResult(await send('Network.setCacheDisabled', { cacheDisabled: false }), 'f setCacheDisabled false');
    okResult(await send('Network.clearBrowserCache', {}), 'f clearBrowserCache');
    console.error('[cdp-intercept] f cache controls OK');
  }

  // g. Unknown requestId -> -32602.
  {
    const r = await send('Fetch.continueRequest', { requestId: 'intercept-99999' });
    errCode(r, -32602, 'g unknown requestId');
    console.error('[cdp-intercept] g unknown requestId -32602 OK');
  }

  // h. Fetch.disable -> no more pauses.
  {
    okResult(await send('Fetch.disable', {}), 'h Fetch.disable');
    log.length = 0;
    pauses.length = 0;
    const nav = await sendTimeout('Page.navigate', { url: `${origin}/plain` });
    okResult(nav, 'h Page.navigate /plain');
    await sleep(300);
    assert(pauses.length === 0, `h no pauses after disable (got ${pauses.length})`);
    console.error('[cdp-intercept] h no pauses after disable OK');
  }

  // i. Response-stage pattern -> -32602.
  {
    const r = await send('Fetch.enable', {
      patterns: [{ urlPattern: '*', requestStage: 'Response' }],
    });
    errCode(r, -32602, 'i Response-stage pattern');
    console.error('[cdp-intercept] i Response-stage pattern -32602 OK');
  }

  // j. Pattern filtering: only /only-this.js pauses.
  {
    const r = await send('Fetch.enable', {
      patterns: [{ urlPattern: '*/only-this*', requestStage: 'Request' }],
    });
    okResult(r, 'j Fetch.enable filtered');
    log.length = 0;
    pauses.length = 0;
    pauseRule = (p) => {
      if (p.request.url.endsWith('/only-this.js')) {
        send('Fetch.fulfillRequest', {
          requestId: p.requestId,
          responseCode: 200,
          responseHeaders: [{ name: 'content-type', value: 'text/javascript' }],
          body: Buffer.from('window.__only = 1;').toString('base64'),
        }).catch(() => {});
      } else {
        send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {});
      }
    };
    const nav = await sendTimeout('Page.navigate', { url: `${origin}/page-filter` });
    okResult(nav, 'j Page.navigate /page-filter');
    await sleep(300);
    assert(pauses.length === 1, `j exactly one pause (got ${pauses.length}: ${JSON.stringify(pauses.map((p) => p.request.url))})`);
    assert(pauses[0].request.url.endsWith('/only-this.js'), `j the pause is only-this.js: ${pauses[0].request.url}`);
    console.error('[cdp-intercept] j only the matching URL pauses OK');
    assert((await evalValue('window.__only')) === 1, 'j fulfilled only-this runs');
    assert((await evalValue('window.__other')) === true, 'j non-matching script loads normally');
    assert(count('/only-this.js') === 0, 'j server never hit for fulfilled script');
    assert(count('/other.js') === 1, `j server hit once for non-matching script (got ${count('/other.js')})`);
    console.error('[cdp-intercept] j filtered fulfill + normal load OK');
    okResult(await send('Fetch.disable', {}), 'j Fetch.disable cleanup');
  }

  console.error('[cdp-intercept] {"ok":true}');
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
} catch (e) {
  fail(e && e.stack ? e.stack : String(e));
}
