// Gate 1 (M81): Playwright over CDP — `XMLHttpRequest`.
//
// connectOverCDP -> newPage -> goto(local fixture) -> evaluate.
// The fixture server (127.0.0.1, no live sites) serves the page
// and the XHR endpoints /ok, /echo, /headers, /404, /slow.
//
// Assertions (plan §3):
//   (1) typeof + instanceof;
//   (2) open() -> readyState 1;
//   (3) send() returns with readyState STILL 1 (the §1.3 rule —
//       asserted synchronously in the same script turn);
//   (4) after the driver polls, readyState 4, status 200,
//       responseText/response/responseURL;
//   (5) getResponseHeader (case-insensitive) + getAllResponseHeaders;
//   (6) POST echo + request header arrival;
//   (7) 404 is a `load`, not an `error`;
//   (8) cross-origin -> `error` event, status 0, responseText "";
//       M151: the request now goes through the hook (real CORS)
//       and fails at DNS for http://example.com/ — the
//       observable shape is unchanged;
//   (9) the throws (send before open, sync open, header before
//       open, bad responseType);
//   (10) abort() after open() (before send()) -> readyState 0.
//   Plus /slow: send() blocks ~300 ms in the inline hook and
//   STILL returns with readyState 1 — the hook ran inline, the
//   transitions are queued, not synchronous.
//   (11)-(18) M151: cross-origin over real CORS (a second
//   origin server with the CORS fixture paths): load, deny,
//   preflight + cache, preflight deny, credentials + cookie,
//   credentials + wildcard, header filtering, redirect
//   responseURL.
//   (19) M152: setRequestHeader silently drops forbidden names
//   (XHR §3.5.2 step 5), same-origin vs the /headers echo.
//
// Usage: node cdp-xhr.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra XHR Fixture</title></head>' +
  '<body style="margin:0">xhr fixture</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  if (url.pathname === '/ok') {
    res.writeHead(200, { 'content-type': 'text/plain', 'X-Test': 'yes' });
    res.end('hello-xhr');
    return;
  }
  if (url.pathname === '/echo') {
    let body = '';
    req.on('data', (c) => {
      body += c;
    });
    req.on('end', () => {
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end(body);
    });
    return;
  }
  if (url.pathname === '/headers') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(req.headers));
    return;
  }
  if (url.pathname === '/404') {
    res.writeHead(404, { 'content-type': 'text/plain' });
    res.end('not-here');
    return;
  }
  if (url.pathname === '/slow') {
    setTimeout(() => {
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end('slow-ok');
    }, 300);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;
const mainOrigin = `http://127.0.0.1:${port}`;

// M151: the second origin (different port) for the
// cross-origin XHR checks (11)-(18). Same shape as the
// cors-fetch gate's X server: the CORS fixture paths with
// the exact headers each check needs, counting OPTIONS per
// path (for the preflight checks).
const optionsByPath = {};
const methodByPath = {};
const count = (table, path) => {
  table[path] = (table[path] || 0) + 1;
};
const xorigin = http.createServer(async (req, res) => {
  let body = '';
  req.on('data', (c) => {
    body += c;
  });
  await new Promise((r) => req.on('end', r));
  const url = new URL(req.url, 'http://127.0.0.1');
  const path = url.pathname;
  const method = req.method;
  count(methodByPath, `${method} ${path}`);
  if (method === 'OPTIONS') count(optionsByPath, path);
  const cors = (extra = {}) => ({ 'content-type': 'text/plain', ...extra });
  if (method === 'OPTIONS') {
    if (path === '/put') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'PUT',
        'access-control-allow-headers': 'X-Custom',
      }));
      res.end();
      return;
    }
    if (path === '/put-deny') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'GET',
      }));
      res.end();
      return;
    }
    res.writeHead(204, cors({ 'access-control-allow-origin': '*' }));
    res.end();
    return;
  }
  switch (path) {
    case '/allow':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('hello-xhr-x');
      return;
    case '/deny':
      res.writeHead(200, cors());
      res.end('hello-xhr-x');
      return;
    case '/put':
    case '/put-deny':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('put-ok');
      return;
    case '/cred':
      res.writeHead(200, cors({
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
      }));
      res.end('cred-ok');
      return;
    case '/cred-wild':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('cred-ok');
      return;
    case '/cookie-set':
      res.writeHead(200, {
        'content-type': 'text/plain',
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
        'set-cookie': 'cors-test=1; Path=/',
      });
      res.end('set-ok');
      return;
    case '/cookie-echo': {
      const seen = (req.headers.cookie || '').includes('cors-test=1');
      res.writeHead(200, cors({
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
      }));
      res.end(seen ? 'cookie-seen:yes' : 'cookie-seen:no');
      return;
    }
    case '/filter':
      res.writeHead(200, {
        'content-type': 'text/plain',
        'access-control-allow-origin': '*',
        'access-control-expose-headers': 'X-Exposed',
        'x-secret': '1',
        'x-exposed': '1',
      });
      res.end('filter-ok');
      return;
    case '/redir':
      res.writeHead(302, { location: '/allow', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/echo-headers':
      res.writeHead(200, { 'content-type': 'application/json', 'access-control-allow-origin': '*' });
      res.end(JSON.stringify({
        method: req.method,
        origin: req.headers.origin ?? null,
        cookie: req.headers.cookie ?? null,
      }));
      return;
    default:
      res.writeHead(404, { 'content-type': 'text/plain' });
      res.end('not found');
  }
});
await new Promise((resolve) => xorigin.listen(0, '127.0.0.1', resolve));
const xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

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
const cdpPort = await new Promise((resolve, reject) => {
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
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-xhr] ${step} OK`);
};
const includes = (got, needle, step) => {
  if (typeof got !== 'string' || !got.includes(needle)) {
    fail(step, `expected ${JSON.stringify(got)} to include ${JSON.stringify(needle)}`);
  }
  console.error(`[cdp-xhr] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // Poll helper: the XHR delivery job runs on drain_jobs
    // between evaluates, so a started request completes across
    // polls; `window.__r` is set by the onload/onerror handler.
    const waitForResult = async (step, timeout = 30_000) => {
      const start = Date.now();
      for (;;) {
        const v = await page.evaluate(() => window.__r);
        if (v !== null && v !== undefined) return v;
        if (Date.now() - start > timeout) fail(step, 'timed out waiting for XHR result');
        await new Promise((r) => setTimeout(r, 50));
      }
    };

    // (1) constructor + instanceof + constants.
    eq(await page.evaluate(() => typeof XMLHttpRequest), 'function', 'typeof XMLHttpRequest');
    eq(
      await page.evaluate(() => new XMLHttpRequest() instanceof XMLHttpRequest),
      true,
      'instanceof XMLHttpRequest',
    );
    eq(await page.evaluate(() => XMLHttpRequest.DONE), 4, 'XMLHttpRequest.DONE');
    eq(await page.evaluate(() => new XMLHttpRequest().UNSENT), 0, 'xhr.UNSENT');

    // (2) open() -> readyState 1.
    eq(
      await page.evaluate(() => {
        const x = new XMLHttpRequest();
        x.open('GET', '/ok');
        return x.readyState;
      }),
      1,
      'open() -> OPENED',
    );

    // (3) send() returns with readyState STILL 1.
    eq(
      await page.evaluate(() => {
        const x = new XMLHttpRequest();
        x.open('GET', '/ok');
        x.send();
        return x.readyState;
      }),
      1,
      'send() returns with readyState still 1',
    );

    // (4) GET /ok -> 4 / 200 / hello-xhr / responseURL.
    await page.evaluate(() => {
      window.__r = null;
      window.__loadend = false;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = {
          status: x.status,
          statusText: x.statusText,
          text: x.responseText,
          response: x.response,
          url: x.responseURL,
          header: x.getResponseHeader('X-Test'),
          headerLower: x.getResponseHeader('x-test'),
          allHeaders: x.getAllResponseHeaders(),
        };
      };
      // loadend always pairs with load (spec §3.5.6 — mandatory
      // in Tier 1, KOREKSI 2026-11-13).
      x.onloadend = () => {
        window.__loadend = true;
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', '/ok');
      x.send();
    });
    const ok = await waitForResult('GET /ok');
    eq(ok.error, undefined, 'GET /ok no error');
    eq(ok.status, 200, 'GET /ok status 200');
    eq(ok.statusText, 'OK', 'GET /ok statusText OK');
    eq(ok.text, 'hello-xhr', 'GET /ok responseText');
    eq(ok.response, 'hello-xhr', 'GET /ok response === responseText');
    eq(ok.url, `http://127.0.0.1:${port}/ok`, 'GET /ok responseURL');
    eq(await page.evaluate(() => window.__loadend), true, 'GET /ok loadend pairs with load');
    // (5) response headers.
    eq(ok.header, 'yes', 'getResponseHeader X-Test');
    eq(ok.headerLower, 'yes', 'getResponseHeader case-insensitive');
    includes(ok.allHeaders, 'x-test: yes', 'getAllResponseHeaders contains x-test');

    // (6) POST echo + request header arrival.
    await page.evaluate(() => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('POST', '/echo');
      x.setRequestHeader('Content-Type', 'text/plain');
      x.send('ping');
    });
    eq((await waitForResult('POST /echo')).text, 'ping', 'POST echo body');
    await page.evaluate(() => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = JSON.parse(x.responseText);
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('POST', '/headers');
      x.setRequestHeader('X-Hello', 'world');
      x.send('x');
    });
    const hdrs = await waitForResult('POST /headers');
    eq(hdrs['x-hello'], 'world', '/headers saw X-Hello');

    // (7) 404 is a `load`, not an `error`.
    await page.evaluate(() => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { load: true, status: x.status, text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { load: false };
      };
      x.open('GET', '/404');
      x.send();
    });
    const nf = await waitForResult('GET /404');
    eq(nf.load, true, '404 fires load');
    eq(nf.status, 404, '404 status');
    eq(nf.text, 'not-here', '404 body');

    // (8) cross-origin -> `error`, status 0, responseText "".
    // The same-origin rejection happens before the hook runs, so
    // no live request is ever made for example.com.
    await page.evaluate(() => {
      window.__r = null;
      window.__loadend = false;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { error: false };
      };
      x.onerror = () => {
        window.__r = { error: true, status: x.status, text: x.responseText, rs: x.readyState };
      };
      x.onloadend = () => {
        window.__loadend = true;
      };
      x.open('GET', 'http://example.com/');
      x.send();
    });
    const xo = await waitForResult('cross-origin');
    eq(xo.error, true, 'cross-origin fires error');
    eq(xo.status, 0, 'cross-origin status 0');
    eq(xo.text, '', 'cross-origin responseText empty');
    eq(xo.rs, 4, 'cross-origin readyState 4');
    eq(await page.evaluate(() => window.__loadend), true, 'cross-origin loadend pairs with error');

    // (9) the throws.
    const errs = await page.evaluate(() => {
      const out = [];
      const t = (fn) => {
        try {
          fn();
          out.push('no-throw');
        } catch (e) {
          out.push(e.name + ': ' + e.message);
        }
      };
      t(() => new XMLHttpRequest().send());
      t(() => {
        const x = new XMLHttpRequest();
        x.open('GET', '/ok', false);
      });
      t(() => {
        const x = new XMLHttpRequest();
        x.setRequestHeader('X-A', '1');
      });
      t(() => {
        const x = new XMLHttpRequest();
        x.open('GET', '/ok');
        x.responseType = 'json';
      });
      // KOREKSI: CONNECT is a forbidden method (SecurityError,
      // spec §3.5.1 step 3).
      t(() => {
        const x = new XMLHttpRequest();
        x.open('CONNECT', '/ok');
      });
      // KOREKSI: withCredentials cannot change once sent
      // (InvalidStateError, spec §3.5.4).
      t(() => {
        const x = new XMLHttpRequest();
        x.open('GET', '/ok');
        x.send();
        x.withCredentials = true;
      });
      return out;
    });
    includes(errs[0], 'InvalidStateError', 'send before open throws');
    includes(errs[1], 'InvalidAccessError', 'sync open throws');
    includes(errs[2], 'InvalidStateError', 'setRequestHeader before open throws');
    includes(errs[3], 'InvalidStateError', 'responseType json throws');
    includes(errs[4], 'SecurityError', 'CONNECT method throws');
    includes(errs[5], 'InvalidStateError', 'withCredentials after send throws');

    // (10) abort() spec behavior (KOREKSI — spec §3.5.7, not
    // the plan's first draft):
    // (a) after open() (before send()) abort() is a NO-OP.
    const abortPre = await page.evaluate(() => {
      const events = [];
      const x = new XMLHttpRequest();
      x.onreadystatechange = () => events.push(x.readyState);
      x.open('GET', '/ok');
      x.abort();
      return { rs: x.readyState, events };
    });
    eq(abortPre.rs, 1, 'abort() before send() is a no-op (stays OPENED)');
    eq(abortPre.events.join(','), '1', 'abort() before send() fires no event');
    // (b) after DONE abort() -> UNSENT silently (no event).
    await page.evaluate(() => {
      window.__r = null;
      window.__events = [];
      const x = new XMLHttpRequest();
      x.onreadystatechange = () => window.__events.push(x.readyState);
      x.onload = () => {
        window.__r = { status: x.status };
      };
      x.open('GET', '/ok');
      x.send();
      window.__x = x;
    });
    await waitForResult('GET /ok for abort-after-done');
    const abortDone = await page.evaluate(() => {
      const before = window.__events.join(',');
      window.__x.abort();
      return {
        rs: window.__x.readyState,
        status: window.__x.status,
        before,
        after: window.__events.join(','),
      };
    });
    eq(abortDone.rs, 0, 'abort() after DONE -> UNSENT');
    eq(abortDone.status, 0, 'abort() after DONE clears status');
    eq(abortDone.before, abortDone.after, 'abort() after DONE fires no event');
    // (c) after send() (before drain) abort() -> DONE + abort +
    // loadend, no load.
    await page.evaluate(() => {
      window.__load = false;
      window.__abort = false;
      window.__loadend = false;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__load = true;
      };
      x.onabort = () => {
        window.__abort = true;
      };
      x.onloadend = () => {
        window.__loadend = true;
      };
      x.open('GET', '/ok');
      x.send();
      x.abort();
      window.__rsAfterAbort = x.readyState;
    });
    eq(await page.evaluate(() => window.__rsAfterAbort), 4, 'abort() after send() -> DONE');
    eq(await page.evaluate(() => window.__abort), true, 'abort() after send() fires abort');
    eq(
      await page.evaluate(() => window.__loadend),
      true,
      'abort() after send() fires loadend',
    );
    eq(await page.evaluate(() => window.__load), false, 'abort() after send() fires no load');

    // /slow: M208 async hook — send() returns immediately
    // with readyState 1 while the request is in flight.
    const t0 = Date.now();
    const slowRs = await page.evaluate(() => {
      const x = new XMLHttpRequest();
      x.open('GET', '/slow');
      x.send();
      return x.readyState;
    });
    const slowMs = Date.now() - t0;
    eq(slowRs, 1, '/slow send() returns with readyState still 1');
    if (slowMs >= 200) {
      fail('/slow send() nonblocking', `expected < 200 ms in send(), got ${slowMs} ms`);
    }
    console.error(`[cdp-xhr] /slow send() nonblocking ${slowMs} ms OK`);
    await page.evaluate(() => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { text: x.responseText };
      };
      x.open('GET', '/slow');
      x.send();
    });
    eq((await waitForResult('GET /slow')).text, 'slow-ok', '/slow completes');

    // (11) M151: cross-origin GET with ACAO * -> load, 200,
    // body, responseURL; and the main request carries Origin
    // (the client adds it on the tainted hop, M142).
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status, text: x.responseText, url: x.responseURL };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/allow');
      x.send();
    }, xOrigin);
    const xa = await waitForResult('cross-origin GET /allow');
    eq(xa.error, undefined, 'cross-origin GET /allow no error');
    eq(xa.status, 200, 'cross-origin GET /allow status 200');
    eq(xa.text, 'hello-xhr-x', 'cross-origin GET /allow body');
    eq(xa.url, `${xOrigin}/allow`, 'cross-origin GET /allow responseURL');
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = JSON.parse(x.responseText);
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/echo-headers');
      x.send();
    }, xOrigin);
    const xh = await waitForResult('cross-origin GET /echo-headers');
    eq(xh.error, undefined, 'cross-origin GET /echo-headers no error');
    eq(xh.origin, mainOrigin, 'cross-origin XHR sends Origin == main origin');

    // (12) M151: cross-origin GET without ACAO -> error,
    // status 0, responseText "" — exactly today's rejection
    // shape (the old tree fails at "cross-origin request not
    // supported", same observable shape).
    await page.evaluate((X) => {
      window.__r = null;
      window.__loadend = false;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { error: false };
      };
      x.onerror = () => {
        window.__r = { error: true, status: x.status, text: x.responseText, rs: x.readyState };
      };
      x.onloadend = () => {
        window.__loadend = true;
      };
      x.open('GET', X + '/deny');
      x.send();
    }, xOrigin);
    const xd = await waitForResult('cross-origin GET /deny');
    eq(xd.error, true, 'cross-origin GET /deny fires error');
    eq(xd.status, 0, 'cross-origin GET /deny status 0');
    eq(xd.text, '', 'cross-origin GET /deny responseText empty');
    eq(xd.rs, 4, 'cross-origin GET /deny readyState 4');
    eq(await page.evaluate(() => window.__loadend), true, 'cross-origin GET /deny loadend pairs with error');

    // (13) M151: cross-origin PUT preflights (one OPTIONS),
    // resolves; a second identical PUT reuses the cache
    // (OPTIONS stays 1, PUT becomes 2).
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status, text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('PUT', X + '/put');
      x.send();
    }, xOrigin);
    const xp = await waitForResult('cross-origin PUT /put');
    eq(xp.error, undefined, 'cross-origin PUT /put no error');
    eq(xp.status, 200, 'cross-origin PUT /put status 200');
    eq(xp.text, 'put-ok', 'cross-origin PUT /put body');
    eq(optionsByPath['/put'] || 0, 1, 'cross-origin PUT /put 1 OPTIONS');
    eq(methodByPath['PUT /put'] || 0, 1, 'cross-origin PUT /put 1 PUT');
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('PUT', X + '/put');
      x.send();
    }, xOrigin);
    await waitForResult('cross-origin PUT /put (2nd)');
    eq(optionsByPath['/put'] || 0, 1, 'cross-origin PUT /put no 2nd OPTIONS (cache)');
    eq(methodByPath['PUT /put'] || 0, 2, 'cross-origin PUT /put 2 PUTs total');

    // (14) M151: cross-origin PUT with Allow-Methods: GET
    // only -> preflight failure, error, status 0; the PUT
    // never reaches the hook.
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { error: false };
      };
      x.onerror = () => {
        window.__r = { error: true, status: x.status };
      };
      x.open('PUT', X + '/put-deny');
      x.send();
    }, xOrigin);
    const xpd = await waitForResult('cross-origin PUT /put-deny');
    eq(xpd.error, true, 'cross-origin PUT /put-deny fires error');
    eq(xpd.status, 0, 'cross-origin PUT /put-deny status 0');
    eq(methodByPath['PUT /put-deny'] || 0, 0, 'cross-origin PUT /put-deny never sent');
    eq(optionsByPath['/put-deny'] || 0, 1, 'cross-origin PUT /put-deny 1 OPTIONS');

    // (15) M151: withCredentials + specific ACAO + ACAC ->
    // load; the cookie set by /cookie-set arrives at
    // /cookie-echo with credentials, and does NOT arrive
    // without them (SameOrigin mode).
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status, text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/cred');
      x.withCredentials = true;
      x.send();
    }, xOrigin);
    const xc = await waitForResult('cross-origin GET /cred withCredentials');
    eq(xc.error, undefined, 'cross-origin GET /cred withCredentials no error');
    eq(xc.status, 200, 'cross-origin GET /cred withCredentials status 200');
    eq(xc.text, 'cred-ok', 'cross-origin GET /cred withCredentials body');
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/cookie-set');
      x.withCredentials = true;
      x.send();
    }, xOrigin);
    await waitForResult('cross-origin GET /cookie-set');
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/cookie-echo');
      x.withCredentials = true;
      x.send();
    }, xOrigin);
    eq((await waitForResult('cross-origin GET /cookie-echo withCredentials')).text, 'cookie-seen:yes', 'cross-origin cookie arrives withCredentials');
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { text: x.responseText };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/cookie-echo');
      x.send();
    }, xOrigin);
    eq((await waitForResult('cross-origin GET /cookie-echo without credentials')).text, 'cookie-seen:no', 'cross-origin cookie does not arrive without withCredentials');

    // (16) M151: withCredentials + ACAO * -> error (the M138
    // rule — credentials mode include is incompatible with a
    // wildcard origin).
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { error: false };
      };
      x.onerror = () => {
        window.__r = { error: true, status: x.status };
      };
      x.open('GET', X + '/cred-wild');
      x.withCredentials = true;
      x.send();
    }, xOrigin);
    const xcw = await waitForResult('cross-origin GET /cred-wild withCredentials');
    eq(xcw.error, true, 'cross-origin GET /cred-wild withCredentials fires error');
    eq(xcw.status, 0, 'cross-origin GET /cred-wild withCredentials status 0');

    // (17) M151: cross-origin response headers are
    // CORS-filtered — X-Secret hidden, X-Exposed visible,
    // getAllResponseHeaders excludes the secret.
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = {
          status: x.status,
          text: x.responseText,
          secret: x.getResponseHeader('X-Secret'),
          exposed: x.getResponseHeader('X-Exposed'),
          all: x.getAllResponseHeaders(),
        };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/filter');
      x.send();
    }, xOrigin);
    const xf = await waitForResult('cross-origin GET /filter');
    eq(xf.error, undefined, 'cross-origin GET /filter no error');
    eq(xf.status, 200, 'cross-origin GET /filter status 200');
    eq(xf.text, 'filter-ok', 'cross-origin GET /filter body');
    eq(xf.secret, null, 'cross-origin GET /filter X-Secret hidden');
    eq(xf.exposed, '1', 'cross-origin GET /filter X-Exposed visible');
    includes(xf.all.toLowerCase(), 'x-exposed: 1', 'cross-origin GET /filter all headers contain x-exposed');
    if (xf.all.toLowerCase().includes('x-secret')) {
      fail('cross-origin GET /filter all headers', 'getAllResponseHeaders leaks x-secret');
    }
    console.error('[cdp-xhr] cross-origin GET /filter all headers exclude x-secret OK');

    // (18) M151: cross-origin 302 -> responseURL is the FINAL
    // URL.
    await page.evaluate((X) => {
      window.__r = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = { status: x.status, text: x.responseText, url: x.responseURL };
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', X + '/redir');
      x.send();
    }, xOrigin);
    const xr = await waitForResult('cross-origin GET /redir');
    eq(xr.error, undefined, 'cross-origin GET /redir no error');
    eq(xr.status, 200, 'cross-origin GET /redir status 200');
    eq(xr.text, 'hello-xhr-x', 'cross-origin GET /redir body');
    eq(xr.url, `${xOrigin}/allow`, 'cross-origin GET /redir responseURL is final URL');

    // (19) M152: setRequestHeader silently drops forbidden
    // names (XHR §3.5.2 step 5). Same-origin GET /headers
    // echoes every header the server saw: Cookie (both
    // cases), Origin, and DNT must be absent, X-Hello and
    // Content-Type present. Same-origin is the discriminating
    // direction — the same-origin send path has NO strip.
    // Two subtleties, both verified by the negctl: (a) the
    // Cookie half does NOT discriminate at the wire — the
    // client OVERWRITES a caller-set Cookie with the jar
    // cookie (`HeaderMap::insert` replaces; step 15 set
    // `cors-test=1` for 127.0.0.1), so the old tree also
    // shows no `x=1` — the Cookie proof is the unit test
    // (`tests/xhr.rs`, hook-level). (b) DNT and Origin DO
    // discriminate at the wire (nothing overwrites them), so
    // the old tree fails here on both. The setRequestHeader
    // calls themselves must not throw (silent return).
    await page.evaluate(() => {
      window.__r = null;
      window.__setErr = null;
      const x = new XMLHttpRequest();
      x.onload = () => {
        window.__r = JSON.parse(x.responseText);
      };
      x.onerror = () => {
        window.__r = { error: true };
      };
      x.open('GET', '/headers');
      try {
        x.setRequestHeader('Cookie', 'x=1');
        x.setRequestHeader('cookie', 'y=2');
        x.setRequestHeader('Origin', 'https://evil.example');
        x.setRequestHeader('DNT', '1');
        x.setRequestHeader('X-Hello', 'world');
        x.setRequestHeader('Content-Type', 'text/plain');
      } catch (e) {
        window.__setErr = e.name + ':' + e.message;
      }
      x.send();
    });
    const xh1 = await waitForResult('M152 setRequestHeader forbidden');
    eq(xh1.error, undefined, 'M152 setRequestHeader echo no error');
    eq(await page.evaluate(() => window.__setErr), null, 'M152 setRequestHeader forbidden names do not throw');
    if (typeof xh1.cookie === 'string' && (xh1.cookie.includes('x=1') || xh1.cookie.includes('y=2'))) {
      fail('M152 setRequestHeader Cookie', `Cookie header was sent: ${JSON.stringify(xh1.cookie)}`);
    }
    console.error('cdp-xhr M152 setRequestHeader Cookie (both cases) not sent OK');
    eq(xh1.origin, undefined, 'M152 setRequestHeader Origin not sent');
    eq(xh1.dnt, undefined, 'M152 setRequestHeader DNT not sent');
    eq(xh1['x-hello'], 'world', 'M152 setRequestHeader X-Hello sent');
    eq(xh1['content-type'], 'text/plain', 'M152 setRequestHeader Content-Type sent');


    console.error('[cdp-xhr] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-xhr] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
  xorigin.close();
}
process.exit(code);
