// Gate 2 (M65): raw BiDi — `network.getData` with
// `dataType: "request"` (the PRIMARY gate for spec shapes).
//
// Phases: (A) a JS `fetch()` POST, field-for-field:
// `beforeRequestSent` with `request.method === "POST"` and
// `request.bodySize === 11` (`"hello=world"`), exactly one
// `responseStarted` + one `responseCompleted` for the same
// request id, both carrying the real method + body size (the
// M59 close), then `network.getData {dataType: "request"}`
// → `{bytes: {type: "string", value: "hello=world"}}` and
// `{dataType: "response"}` → the echo JSON; (B) a GET fetch's
// `getData {dataType: "request"}` → empty bytes
// (`{type: "string", value: ""}`), never an error — and the
// document GET the same; (C) errors: unknown id (both
// dataTypes) → `no such request` + the verbatim message
// Puppeteer maps, bad dataType → `invalid argument`, missing
// request id → `invalid argument`; (D) a POST to `/drop`
// (the fixture destroys the socket) → `network.fetchError`
// carrying `request.method === "POST"` and
// `request.bodySize === 11` — the error path reads the table
// too, and the entry is dropped.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node raw-network-post-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';

const BIN = '/home/hatch/workspace/veyra/target/debug/veyra';

const pageHtml =
  `<html><head><title>Post</title></head><body><p id="t">none</p><script>` +
  `async function run() {
    const out = {};
    const r1 = await fetch('/echo');
    out.get = await r1.text();
    const r2 = await fetch('/echo', { method: 'POST', body: 'hello=world' });
    out.post = await r2.text();
    document.getElementById('t').textContent = JSON.stringify(out);
    window.__done = true;
  }
  run();` +
  `</script></body></html>`;

let failures = 0;
function ok(cond, name, extra = '') {
  if (cond) console.log(`[raw-network-post-bidi] ${name} OK`);
  else {
    failures++;
    console.error(`FAIL ${name}: ${extra}`);
  }
}
function eq(actual, expected, name, extra = '') {
  ok(actual === expected, name, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}${extra ? ` (${extra})` : ''}`);
}
function fail(message) {
  console.error(`Error: ${message}`);
  process.exit(1);
}

async function main() {
  const hits = { '/page': 0, '/echo': 0, '/drop': 0 };
  const fixture = http.createServer((req, res) => {
    const p = new URL(req.url, 'http://127.0.0.1').pathname;
    if (p in hits) hits[p]++;
    if (p === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
      return;
    }
    if (p === '/echo') {
      const chunks = [];
      req.on('data', (c) => chunks.push(c));
      req.on('end', () => {
        const body = Buffer.concat(chunks).toString('utf8');
        const echo = JSON.stringify({
          method: req.method,
          body,
          contentType: req.headers['content-type'] || '',
        });
        res.writeHead(200, {
          'content-type': 'application/json',
          'cache-control': 'no-store',
        });
        res.end(echo);
      });
      return;
    }
    if (p === '/drop') {
      // The request arrived; kill the socket before answering
      // so the client sees a network failure.
      req.socket.destroy();
      return;
    }
    res.writeHead(404);
    res.end();
  });
  await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(BIN, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (c) => {
    serverErr += c.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no ws url in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(t);
        resolve(m[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(t);
      reject(new Error(`server exited ${code}: ${serverErr}`));
    });
  });

  const connect = async () => {
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    const events = [];
    ws.onmessage = (msg) => {
      let v;
      try {
        v = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (v.type === 'event') {
        events.push(v);
        return;
      }
      const e = pending.get(v.id);
      if (e) {
        pending.delete(v.id);
        e(v);
      }
    };
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = () => reject(new Error('ws connect failed'));
      setTimeout(() => reject(new Error('ws open timeout')), 10000);
    });
    const send = (method, params = {}) =>
      new Promise((resolve) => {
        const id = nextId++;
        pending.set(id, resolve);
        ws.send(JSON.stringify({ id, method, params }));
      });
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    return { ws, send, sleep, events };
  };

  const waitFor = async (cond, timeoutMs, name) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (cond()) return;
      await new Promise((r) => setTimeout(r, 50));
    }
    fail(`timeout waiting for ${name}`);
  };

  let s1;
  try {
    s1 = await connect();
    const sn1 = await s1.send('session.new', { capabilities: {} });
    eq(sn1.type, 'success', 's1-session-new');
    const sub1 = await s1.send('session.subscribe', { events: ['network'] });
    // M245: getData needs a data collector (spec model).
    await s1.send('network.addDataCollector', { dataTypes: ['request', 'response'], maxEncodedDataSize: 20000000 });
    eq(sub1.type, 'success', 's1-subscribe-network');
    const created = await s1.send('browsingContext.create', { type: 'tab' });
    eq(created.type, 'success', 's1-create-tab');
    const ctx = created.result.context;

    const forUrl = (api, from, method, url) =>
      api.events
        .slice(from)
        .filter((e) => e.method === method && e.params.request?.url === url);
    const getData = async (api, dataType, request) =>
      api.send('network.getData', { dataType, request });

    // --- Phase A: the POST, field-for-field.
    const fromA = s1.events.length;
    const nav = await s1.send('browsingContext.navigate', { context: ctx, url: `${origin}/page` });
    eq(nav.type, 'success', 'A-navigate');
    await waitFor(
      () => forUrl(s1, fromA, 'network.responseCompleted', `${origin}/echo`).length >= 2,
      10000,
      'A-both-echo-fetches-complete'
    );
    await s1.sleep(300);
    const brsPost = forUrl(s1, fromA, 'network.beforeRequestSent', `${origin}/echo`).filter(
      (e) => e.params.request.method === 'POST'
    );
    eq(brsPost.length, 1, 'A-one-post-brs', `got ${brsPost.length}`);
    const postId = brsPost[0].params.request.request;
    eq(brsPost[0].params.isBlocked, false, 'A-post-brs-unblocked');
    eq(brsPost[0].params.redirectCount, 0, 'A-post-brs-redirect-count');
    eq(brsPost[0].params.request.bodySize, 11, 'A-post-brs-body-size');
    const rsPost = forUrl(s1, fromA, 'network.responseStarted', `${origin}/echo`).filter(
      (e) => e.params.request.request === postId
    );
    eq(rsPost.length, 1, 'A-one-post-response-started');
    eq(rsPost[0].params.response.status, 200, 'A-post-response-started-200');
    eq(rsPost[0].params.request.method, 'POST', 'A-post-rs-method');
    eq(rsPost[0].params.request.bodySize, 11, 'A-post-rs-body-size');
    const rcPost = forUrl(s1, fromA, 'network.responseCompleted', `${origin}/echo`).filter(
      (e) => e.params.request.request === postId
    );
    eq(rcPost.length, 1, 'A-one-post-response-completed');
    eq(rcPost[0].params.response.status, 200, 'A-post-response-completed-200');
    eq(rcPost[0].params.request.method, 'POST', 'A-post-rc-method');
    eq(rcPost[0].params.request.bodySize, 11, 'A-post-rc-body-size');
    // getData, request arm: the exact posted bytes.
    const reqData = await getData(s1, 'request', postId);
    eq(reqData.type, 'success', 'A-getdata-request-success');
    eq(reqData.result.bytes.type, 'string', 'A-getdata-request-string');
    eq(reqData.result.bytes.value, 'hello=world', 'A-getdata-request-bytes');
    // getData, response arm: the echo JSON.
    const resData = await getData(s1, 'response', postId);
    eq(resData.type, 'success', 'A-getdata-response-success');
    const echoJson = JSON.parse(resData.result.bytes.value);
    eq(echoJson.method, 'POST', 'A-getdata-response-method');
    eq(echoJson.body, 'hello=world', 'A-getdata-response-body');
    eq(echoJson.contentType, 'text/plain;charset=UTF-8', 'A-getdata-response-content-type');
    // The page saw the same echo in-band.
    const evalT = await s1.send('script.evaluate', {
      target: { context: ctx },
      expression: "document.getElementById('t').textContent",
      awaitPromise: false,
    });
    eq(evalT.type, 'success', 'A-evaluate-t');
    const out = JSON.parse(evalT.result.result.value);
    eq(JSON.parse(out.post).body, 'hello=world', 'A-page-post-echo');
    eq(JSON.stringify(hits), JSON.stringify({ '/page': 1, '/echo': 2, '/drop': 0 }), 'A-hits');

    // --- Phase B: a GET's request body is empty bytes, never
    // an error — the GET fetch and the document GET alike.
    const brsGet = forUrl(s1, fromA, 'network.beforeRequestSent', `${origin}/echo`).filter(
      (e) => e.params.request.method === 'GET'
    );
    eq(brsGet.length, 1, 'B-one-get-brs');
    const getId = brsGet[0].params.request.request;
    eq(brsGet[0].params.request.bodySize, 0, 'B-get-brs-body-size-zero');
    const getReqData = await getData(s1, 'request', getId);
    eq(getReqData.type, 'success', 'B-getdata-request-success');
    eq(getReqData.result.bytes.type, 'string', 'B-getdata-request-string');
    eq(getReqData.result.bytes.value, '', 'B-getdata-request-empty');
    const docBrs = s1.events
      .slice(fromA)
      .filter((e) => e.method === 'network.beforeRequestSent' && e.params.request.url === `${origin}/page`);
    eq(docBrs.length, 1, 'B-one-doc-brs');
    const docReqData = await getData(s1, 'request', docBrs[0].params.request.request);
    eq(docReqData.type, 'success', 'B-doc-getdata-success');
    eq(docReqData.result.bytes.value, '', 'B-doc-getdata-empty');

    // --- Phase C: errors.
    const unknownReq = await getData(s1, 'request', 'req-nope');
    eq(unknownReq.type, 'error', 'C-unknown-request-error');
    eq(unknownReq.error, 'no such network data', 'C-unknown-request-code');
    eq(unknownReq.message, 'no such network data', 'C-unknown-request-message');
    const unknownRes = await getData(s1, 'response', 'req-nope');
    eq(unknownRes.type, 'error', 'C-unknown-response-error');
    eq(unknownRes.error, 'no such network data', 'C-unknown-response-code');
    const badType = await s1.send('network.getData', { dataType: 'bogus', request: postId });
    eq(badType.type, 'error', 'C-bad-datatype-error');
    eq(badType.error, 'invalid argument', 'C-bad-datatype-code');
    const missingReq = await s1.send('network.getData', { dataType: 'request' });
    eq(missingReq.type, 'error', 'C-missing-request-error');
    eq(missingReq.error, 'invalid argument', 'C-missing-request-code');

    // --- Phase D: a failed POST still carries the real method
    // + body size on its fetchError.
    const fromD = s1.events.length;
    const evalDrop = await s1.send('script.evaluate', {
      target: { context: ctx },
      expression:
        "fetch('/drop', { method: 'POST', body: 'hello=world' }).then(r => 'ok:' + r.status).catch(e => 'err:' + e.name)",
      awaitPromise: true,
    });
    eq(evalDrop.type, 'success', 'D-evaluate-drop');
    ok(
      String(evalDrop.result.result.value).startsWith('err:'),
      'D-evaluate-drop-rejected',
      JSON.stringify(evalDrop.result)
    );
    await waitFor(
      () => forUrl(s1, fromD, 'network.fetchError', `${origin}/drop`).length >= 1,
      10000,
      'D-fetch-error-arrives'
    );
    const feD = forUrl(s1, fromD, 'network.fetchError', `${origin}/drop`);
    eq(feD.length, 1, 'D-one-fetch-error');
    eq(feD[0].params.request.method, 'POST', 'D-fetch-error-method');
    eq(feD[0].params.request.bodySize, 11, 'D-fetch-error-body-size');
    const brsD = forUrl(s1, fromD, 'network.beforeRequestSent', `${origin}/drop`);
    eq(brsD.length, 1, 'D-one-drop-brs');
    eq(brsD[0].params.request.request, feD[0].params.request.request, 'D-same-request-id');
    eq(hits['/drop'], 1, 'D-drop-one-hit');

    if (failures > 0) {
      console.error(`[raw-network-post-bidi] ${failures} FAILURES`);
      process.exit(1);
    }
    console.log('[raw-network-post-bidi] ALL STEPS OK');
  } finally {
    if (s1) s1.ws.close();
    server.kill();
    fixture.close();
  }
}

main().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
