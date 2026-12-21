// Gate 1 (M82): Playwright over CDP — `WebSocket` (Tier 1).
//
// connectOverCDP -> newPage -> goto(local fixture) -> evaluate.
// The fixture is TWO local servers on 127.0.0.1 (no live sites):
// an HTTP server serving the page, and a `ws` echo server on a
// DIFFERENT port — cross-origin by design (the WS has no
// same-origin gate; the `Origin` header is the page's origin).
// The echo server echoes text + binary, sends one binary frame
// for the text "send-binary", closes 1000 "bye" on /close-1000,
// and selects the "chat" subprotocol when offered.
//
// Assertion groups (plan §3):
//   (1) typeof + instanceof + constants;
//   (2) constructor validation (bad scheme, duplicate / invalid
//       protocol, non-string protocols);
//   (3) open: onopen fires, readyState 1, protocol "" / "chat";
//   (4) echo while the page sits IDLE — send, then poll ONLY via
//       evaluate (no navigation): the Risk #1 proof — the tick
//       pump delivers the echo with no new navigation;
//   (5) cross-origin: different-port open succeeds; the
//       handshake carried Origin = the page origin;
//   (6) binary delivery (M178): a binary frame produces an
//       onmessage with a Blob and the
//       socket stays usable (a later text echo still arrives);
//   (7) close handshake: client close(1000, "done") -> onclose
//       code 1000, wasClean true; server close on /close-1000 ->
//       onclose code 1000, reason "bye", wasClean true;
//   (8) handshake failure (dead port): onerror THEN onclose,
//       code 1006, wasClean false, readyState 3;
//   (9) the throws (send before open, non-string send, bad close
//       code, reason > 123 bytes);
//   (10) close() while CONNECTING -> CLOSING, no open event.
//
// Usage: node cdp-websocket.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
import { WebSocketServer } from 'ws';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra WebSocket Fixture</title></head>' +
  '<body style="margin:0">ws fixture</body></html>';

// The last WebSocket handshake headers, for the Origin /
// protocol assertions (read back over plain HTTP).
let lastHandshake = null;

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  if (url.pathname === '/last-handshake') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(lastHandshake ?? {}));
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const httpPort = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${httpPort}/`;

const wss = new WebSocketServer({
  port: 0,
  host: '127.0.0.1',
  // Select "chat" when the client offers it (the /proto test);
  // no protocols offered -> no selection.
  handleProtocols: (protocols) =>
    protocols.has('chat') ? 'chat' : false,
});
await new Promise((resolve) => wss.on('listening', resolve));
const wsPort = wss.address().port;
const wsUrl = `ws://127.0.0.1:${wsPort}/`;
wss.on('connection', (ws, req) => {
  lastHandshake = {
    origin: req.headers.origin ?? null,
    protocols: req.headers['sec-websocket-protocol'] ?? null,
    url: req.url,
  };
  if (req.url === '/close-1000') {
    ws.close(1000, 'bye');
    return;
  }
  ws.on('message', (data, isBinary) => {
    if (isBinary) {
      ws.send(data);
      return;
    }
    const text = data.toString();
    if (text === 'send-binary') {
      ws.send(Buffer.from([0x62, 0x69, 0x6e]));
      return;
    }
    ws.send(text);
  });
});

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
  console.error(`[cdp-websocket] ${step} OK`);
};
const includes = (got, needle, step) => {
  if (typeof got !== 'string' || !got.includes(needle)) {
    fail(step, `expected ${JSON.stringify(got)} to include ${JSON.stringify(needle)}`);
  }
  console.error(`[cdp-websocket] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // Poll helper: the WS delivery job runs on drain_jobs
    // between evaluates, so a sent message completes across
    // polls; `window.__r` is set by the onmessage/onclose
    // handler.
    const waitForResult = async (step, timeout = 30_000) => {
      const start = Date.now();
      for (;;) {
        const v = await page.evaluate(() => window.__r);
        if (v !== null && v !== undefined) return v;
        if (Date.now() - start > timeout) fail(step, 'timed out waiting for WS result');
        await new Promise((r) => setTimeout(r, 50));
      }
    };

    // (1) typeof + instanceof + constants.
    eq(await page.evaluate(() => typeof WebSocket), 'function', 'typeof WebSocket');
    eq(
      await page.evaluate(() => new WebSocket('ws://127.0.0.1:1/') instanceof WebSocket),
      true,
      'instanceof WebSocket',
    );
    eq(await page.evaluate(() => WebSocket.CONNECTING), 0, 'WebSocket.CONNECTING');
    eq(await page.evaluate(() => WebSocket.OPEN), 1, 'WebSocket.OPEN');
    eq(await page.evaluate(() => WebSocket.CLOSING), 2, 'WebSocket.CLOSING');
    eq(await page.evaluate(() => WebSocket.CLOSED), 3, 'WebSocket.CLOSED');

    // (2) constructor validation.
    const ctorErrs = await page.evaluate(() => {
      const out = [];
      const t = (fn) => {
        try {
          fn();
          out.push('no-throw');
        } catch (e) {
          out.push(`${e.name}: ${e.message}`);
        }
      };
      t(() => new WebSocket('http://127.0.0.1:1/'));
      t(() => new WebSocket('ws://127.0.0.1:1/', ['chat', 'chat']));
      t(() => new WebSocket('ws://127.0.0.1:1/', ['bad proto']));
      t(() => new WebSocket('ws://127.0.0.1:1/', 42));
      t(() => new WebSocket());
      return out;
    });
    includes(ctorErrs[0], 'SyntaxError', 'http: URL throws SyntaxError');
    includes(ctorErrs[1], 'SyntaxError', 'duplicate protocol throws SyntaxError');
    includes(ctorErrs[2], 'SyntaxError', 'invalid protocol token throws SyntaxError');
    includes(ctorErrs[3], 'TypeError', 'non-string protocols throws TypeError');
    includes(ctorErrs[4], 'TypeError', 'missing URL throws TypeError');

    // (3) open: onopen fires, readyState 1, protocol "".
    await page.evaluate((url) => {
      window.__r = null;
      const ws = new WebSocket(url);
      window.__ws = ws;
      ws.onopen = () => {
        window.__r = {
          rs: ws.readyState,
          protocol: ws.protocol,
          url: ws.url,
          extensions: ws.extensions,
          bufferedAmount: ws.bufferedAmount,
        };
      };
      ws.onerror = () => {
        window.__r = { error: true };
      };
    }, wsUrl);
    const opened = await waitForResult('open');
    eq(opened.error, undefined, 'open: no error');
    eq(opened.rs, 1, 'open: readyState 1');
    eq(opened.protocol, '', 'open: protocol empty (none offered)');
    eq(opened.url, wsUrl, 'open: url attribute');
    eq(opened.extensions, '', 'open: extensions empty');
    eq(opened.bufferedAmount, 0, 'open: bufferedAmount 0');
    // The handshake carried Origin = the page origin and no
    // Sec-WebSocket-Protocol (none offered).
    const hs1 = await (await fetch(`${fixtureUrl}last-handshake`)).json();
    eq(hs1.origin, fixtureUrl.slice(0, -1), 'handshake Origin is the page origin');
    eq(hs1.protocols, null, 'handshake offers no subprotocol');

    // (3b) protocol negotiation: offer ['chat', 'superchat'],
    // the server selects 'chat'.
    await page.evaluate((url) => {
      window.__r = null;
      const ws = new WebSocket(url, ['chat', 'superchat']);
      window.__ws2 = ws;
      ws.onopen = () => {
        window.__r = { rs: ws.readyState, protocol: ws.protocol };
      };
      ws.onerror = () => {
        window.__r = { error: true };
      };
    }, `${wsUrl}proto`);
    const opened2 = await waitForResult('open with protocols');
    eq(opened2.error, undefined, 'proto open: no error');
    eq(opened2.rs, 1, 'proto open: readyState 1');
    eq(opened2.protocol, 'chat', 'proto open: server selected chat');
    const hs2 = await (await fetch(`${fixtureUrl}last-handshake`)).json();
    eq(hs2.protocols, 'chat, superchat', 'handshake offered chat, superchat');
    await page.evaluate(() => window.__ws2.close());

    // (4) echo while the page sits IDLE — send, then poll ONLY
    // via evaluate (no navigation): the Risk #1 proof.
    await page.evaluate(() => {
      window.__r = null;
      const ws = window.__ws;
      ws.onmessage = (e) => {
        window.__r = { data: e.data, targetIsWs: e.target === ws };
      };
      ws.send('hello-ws');
    });
    const echo = await waitForResult('echo while idle');
    eq(echo.data, 'hello-ws', 'echo while idle: data round-trips');
    eq(echo.targetIsWs, true, 'echo while idle: event.target is the WS');

    // (5) cross-origin is already proven by (3): the page is on
    // the HTTP port, the WS on a different port, and the open
    // succeeded. Assert the ports really differ.
    if (httpPort === wsPort) fail('cross-origin', 'fixture ports must differ');
    console.error('[cdp-websocket] cross-origin: different-port open OK');

    // (6) binary delivery (M178; M82 dropped these): the
    // server answers "send-binary" with one binary frame —
    // onmessage fires with a Blob (default binaryType), and
    // the socket stays usable.
    await page.evaluate(() => {
      window.__r = null;
      const ws = window.__ws;
      ws.onmessage = (e) => {
        const d = e.data;
        window.__r = {
          isBlob: typeof Blob === 'function' && d instanceof Blob,
          size: d && d.size,
          type: d && d.type,
        };
        if (d && typeof d.text === 'function') {
          d.text().then((t) => { window.__r.text = t; });
        }
      };
      ws.send('send-binary');
    });
    const binMsg = await waitForResult('binary delivery');
    eq(binMsg.isBlob, true, 'binary delivery: data is a Blob');
    eq(binMsg.size, 3, 'binary delivery: Blob size 3');
    eq(binMsg.type, '', 'binary delivery: Blob type empty');
    eq(
      await page.evaluate(() => window.__ws.readyState),
      1,
      'binary delivery: socket still OPEN',
    );
    await page.evaluate(() => {
      window.__r = null;
      window.__ws.onmessage = (e) => {
        window.__r = { data: e.data };
      };
      window.__ws.send('still-alive');
    });
    eq((await waitForResult('still-alive after binary')).data, 'still-alive', 'binary delivery: text echo still works');

    // (7) close handshake — client-initiated.
    await page.evaluate(() => {
      window.__r = null;
      const ws = window.__ws;
      ws.onclose = (e) => {
        window.__r = {
          code: e.code,
          reason: e.reason,
          wasClean: e.wasClean,
          rs: ws.readyState,
          targetIsWs: e.target === ws,
        };
      };
      ws.close(1000, 'done');
    });
    const closed = await waitForResult('client close');
    eq(closed.code, 1000, 'client close: code 1000');
    eq(closed.reason, 'done', 'client close: reason done');
    eq(closed.wasClean, true, 'client close: wasClean');
    eq(closed.rs, 3, 'client close: readyState 3');
    eq(closed.targetIsWs, true, 'client close: event.target is the WS');

    // (7b) close handshake — server-initiated on /close-1000.
    await page.evaluate((url) => {
      window.__r = null;
      const ws = new WebSocket(url);
      ws.onclose = (e) => {
        window.__r = { code: e.code, reason: e.reason, wasClean: e.wasClean };
      };
      ws.onerror = () => {
        window.__r = { error: true };
      };
    }, `${wsUrl}close-1000`);
    const closed2 = await waitForResult('server close');
    eq(closed2.error, undefined, 'server close: no error event');
    eq(closed2.code, 1000, 'server close: code 1000');
    eq(closed2.reason, 'bye', 'server close: reason bye');
    eq(closed2.wasClean, true, 'server close: wasClean');

    // (8) handshake failure (dead port): onerror THEN onclose,
    // code 1006, wasClean false, readyState 3.
    const dead = await new Promise((resolve) => {
      const s = http.createServer();
      s.listen(0, '127.0.0.1', () => {
        const p = s.address().port;
        s.close(() => resolve(p));
      });
    });
    await page.evaluate((url) => {
      window.__events = [];
      window.__r = null;
      const ws = new WebSocket(url);
      ws.onerror = () => window.__events.push('error');
      ws.onclose = (e) => {
        window.__events.push('close');
        window.__r = { code: e.code, wasClean: e.wasClean, rs: ws.readyState };
      };
      ws.onopen = () => window.__events.push('open');
    }, `ws://127.0.0.1:${dead}/`);
    const failed = await waitForResult('handshake failure');
    eq(failed.code, 1006, 'handshake failure: code 1006');
    eq(failed.wasClean, false, 'handshake failure: not clean');
    eq(failed.rs, 3, 'handshake failure: readyState 3');
    eq(
      await page.evaluate(() => window.__events.join(',')),
      'error,close',
      'handshake failure: error before close',
    );

    // (9) the throws.
    const errs = await page.evaluate(() => {
      const out = [];
      const t = (fn) => {
        try {
          fn();
          out.push('no-throw');
        } catch (e) {
          // Real SyntaxErrors carry the name in `e.name`, not
          // the message (unlike the TypeError-with-name-in-
          // message convention for InvalidStateError etc.).
          out.push(`${e.name}: ${e.message}`);
        }
      };
      t(() => new WebSocket('ws://127.0.0.1:1/').send('hi'));
      t(() => {
        const ws = new WebSocket('ws://127.0.0.1:1/');
        ws.onopen = () => ws.send(42);
      });
      t(() => new WebSocket('ws://127.0.0.1:1/').close(1005));
      t(() => new WebSocket('ws://127.0.0.1:1/').close(1000, 'x'.repeat(124)));
      return out;
    });
    includes(errs[0], 'InvalidStateError', 'send before open throws');
    includes(errs[2], 'InvalidAccessError', 'close(1005) throws');
    includes(errs[3], 'SyntaxError', 'close reason > 123 bytes throws');
    // The non-string send (errs[1]) only throws when the socket
    // opens; assert it live on the open socket instead.
    await page.evaluate((url) => {
      window.__r = null;
      const ws = new WebSocket(url);
      ws.onopen = () => {
        try {
          ws.send(42);
          window.__r = 'no-throw';
        } catch (e) {
          window.__r = `${e.name}: ${e.message}`;
        }
        ws.close();
      };
    }, wsUrl);
    includes(await waitForResult('non-string send on open'), 'TypeError', 'send(non-string) throws TypeError');

    // (10) close() while CONNECTING -> CLOSING, no open event.
    const connecting = await page.evaluate((url) => {
      const events = [];
      const ws = new WebSocket(url);
      ws.onopen = () => events.push('open');
      ws.onclose = () => events.push('close');
      ws.close();
      return { rs: ws.readyState, events };
    }, wsUrl);
    eq(connecting.rs, 2, 'close() while CONNECTING -> CLOSING');
    eq(connecting.events.join(','), '', 'close() while CONNECTING fires no open');

    console.error('[cdp-websocket] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-websocket] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  wss.close();
  fixture.close();
}
process.exit(code);
