// Gate 1 (M96): raw-WebSocket CDP — exception surfacing.
// Spawns `veyra devtools --port 0`, then proves over raw CDP that
// script errors recorded by `Engine::script_errors()` surface as
// `Runtime.exceptionThrown` events, one per new error, from every
// command that can produce one:
//   (a) bundle-eval throw at load — navigate (5);
//   (b) `Runtime.evaluate` throw — result exceptionDetails AND
//       one event (7);
//   (c) timer throw — surfaces on a later command's drain (2);
//   (d) `Page.addScriptToEvaluateOnNewDocument` runImmediately
//       throwing (2);
//   (e) no-throw control — navigate + evaluate + callFunctionOn
//       produce zero events (2);
//   (f) dedup — a clean command after a throw adds nothing, and
//       no error is ever delivered twice (8);
//   (g) external-script throw — the event URL is the throwing
//       script's URL, not the document URL (2);
//   (h) `Runtime.callFunctionOn` throw — result exceptionDetails
//       AND one event (4);
//   (i) exceptionIds strictly increase across the run (2);
//   plus 1: no consoleAPICalled events were produced.
// 35 assertions total.
//
// The fixture server (127.0.0.1, no live sites) serves a clean
// page, a page whose inline script throws at load, a page whose
// external script throws, and a page whose timer throws after
// writing a marker.
//
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-exceptions.mjs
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

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const cleanHtml =
  '<!doctype html><html><head><title>clean</title></head>' +
  '<body style="margin:0"><div id="t">ok</div></body></html>';
const bundleHtml =
  '<!doctype html><html><head><title>bundle</title></head>' +
  '<body style="margin:0"><div id="t">loaded</div>' +
  "<script>throw new Error('bundle-boom');</script>" +
  '</body></html>';
const extHtml =
  '<!doctype html><html><head><title>ext</title></head>' +
  '<body style="margin:0"><div id="t">loaded</div>' +
  '<script src="/ext.js"></script>' +
  '</body></html>';
const timerHtml =
  '<!doctype html><html><head><title>timer</title></head>' +
  '<body style="margin:0"><div id="t">ok</div>' +
  "<script>setTimeout(function () { document.getElementById('t').textContent = 'fired'; throw new Error('timer-boom'); }, 0);</script>" +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(cleanHtml);
  } else if (url.pathname === '/bundle') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(bundleHtml);
  } else if (url.pathname === '/ext') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(extHtml);
  } else if (url.pathname === '/ext.js') {
    res.writeHead(200, { 'content-type': 'application/javascript' });
    res.end("throw new Error('ext-boom');");
  } else if (url.pathname === '/timer') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(timerHtml);
  } else {
    res.writeHead(404);
    res.end();
  }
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

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(`${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-exceptions] ${step} OK`);
};
const ok = (cond, step) => {
  if (!cond) fail(step);
  console.error(`[cdp-exceptions] ${step} OK`);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) fail('a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  // Events arrive after the command response (they are sent as
  // `extra`), so every assertion drains them after a short wait.
  const exceptionEvents = [];
  const consoleEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'Runtime.exceptionThrown') {
      exceptionEvents.push(value.params);
    } else if (value.method === 'Runtime.consoleAPICalled') {
      consoleEvents.push(value.params);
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
  // Drain: wait for `extra` events to land, then snapshot the
  // exception events collected so far.
  const drain = async (ms = 300) => {
    await sleep(ms);
    return exceptionEvents.slice();
  };
  const exceptionsWith = (events, needle) =>
    events.filter((p) => (p.exceptionDetails?.exception?.description ?? '').includes(needle));
  const evalRaw = async (expression, awaitPromise = false) => {
    const r = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise,
    });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    return r.result;
  };
  const evalValue = async (expression, awaitPromise = false) => {
    const result = await evalRaw(expression, awaitPromise);
    if (result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(result.exceptionDetails)}`);
    }
    return result?.result?.value;
  };
  const navigate = async (url) => {
    const nav = await send('Page.navigate', { url });
    if (nav.result === undefined) fail(`Page.navigate ${url} failed: ${JSON.stringify(nav)}`);
  };

  const enable = await send('Runtime.enable', {});
  if (enable.result === undefined) fail(`Runtime.enable succeeds: ${JSON.stringify(enable)}`);
  const pageEnable = await send('Page.enable', {});
  if (pageEnable.result === undefined) fail(`Page.enable succeeds: ${JSON.stringify(pageEnable)}`);

  // (a) bundle-eval throw at load.
  await navigate(`${fixtureUrl}bundle`);
  let events = await drain();
  eq(exceptionsWith(events, 'bundle-boom').length, 1, '(a) one exceptionThrown for the bundle throw');
  const bundleEvent = exceptionsWith(events, 'bundle-boom')[0];
  eq(bundleEvent.exceptionDetails.text, 'Uncaught', '(a) exceptionDetails.text is Uncaught');
  ok(
    bundleEvent.exceptionDetails.exception.description.includes('bundle-boom'),
    '(a) exception description carries the message',
  );
  eq(bundleEvent.exceptionDetails.url, `${fixtureUrl}bundle`, '(a) inline-script throw reports the document URL');
  ok(typeof bundleEvent.timestamp === 'number', '(a) exceptionThrown carries a timestamp');

  // (f, part 1) a clean evaluate after the load-throw adds
  // nothing — the bundle error is never delivered twice.
  await evalValue('1 + 1');
  events = await drain();
  eq(exceptionsWith(events, 'bundle-boom').length, 1, '(f) bundle-boom still delivered exactly once');

  // (b) Runtime.evaluate throw: result exceptionDetails AND one event.
  const beforeEval = exceptionEvents.length;
  const evalResult = await evalRaw("throw new Error('eval-boom')");
  ok(evalResult?.exceptionDetails !== undefined, '(b) evaluate result carries exceptionDetails');
  eq(evalResult.exceptionDetails.text, 'Uncaught', '(b) result exceptionDetails.text is Uncaught');
  ok(
    evalResult.exceptionDetails.exception.description.includes('eval-boom'),
    '(b) result exception description carries the message',
  );
  eq(evalResult.exceptionDetails.url, `${fixtureUrl}bundle`, '(b) result exceptionDetails.url is the document URL');
  events = await drain();
  eq(events.length - beforeEval, 1, '(b) exactly one new exceptionThrown for the evaluate throw');
  const evalEvent = exceptionsWith(events, 'eval-boom')[0];
  eq(evalEvent.exceptionDetails.url, `${fixtureUrl}bundle`, '(b) event URL is the document URL');
  ok(
    evalEvent.exceptionDetails.exception.description.includes('eval-boom'),
    '(b) event exception description carries the message',
  );

  // (c) timer throw — surfaces on a later command's drain.
  await navigate(`${fixtureUrl}timer`);
  for (let i = 0; i < 100; i++) {
    const marker = await evalValue("document.getElementById('t').textContent");
    if (marker === 'fired') break;
    await sleep(100);
    if (i === 99) fail('timer did not fire in 10s');
  }
  events = await drain();
  eq(exceptionsWith(events, 'timer-boom').length, 1, '(c) one exceptionThrown for the timer throw');
  ok(
    exceptionsWith(events, 'timer-boom')[0].exceptionDetails.exception.description.includes('timer-boom'),
    '(c) timer event description carries the message',
  );

  // (e) no-throw control.
  const beforeClean = exceptionEvents.length;
  await navigate(`${fixtureUrl}`);
  await evalValue('1 + 1');
  const callOk = await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function () { return 42; }',
    returnByValue: true,
  });
  if (callOk.error) fail(`clean callFunctionOn errored: ${JSON.stringify(callOk.error)}`);
  eq(callOk.result?.result?.value, 42, '(e) clean callFunctionOn returns its value');
  events = await drain();
  eq(events.length - beforeClean, 0, '(e) no events for clean navigate + evaluate + callFunctionOn');

  // (d) addScriptToEvaluateOnNewDocument runImmediately throwing.
  const beforeInit = exceptionEvents.length;
  const addScript = await send('Page.addScriptToEvaluateOnNewDocument', {
    source: "throw new Error('init-boom')",
    runImmediately: true,
  });
  if (addScript.result?.identifier === undefined) {
    fail(`addScriptToEvaluateOnNewDocument succeeds: ${JSON.stringify(addScript)}`);
  }
  events = await drain();
  eq(events.length - beforeInit, 1, '(d) one exceptionThrown for the runImmediately throw');
  ok(
    exceptionsWith(events, 'init-boom').length === 1,
    '(d) runImmediately event description carries the message',
  );
  // The init script stays registered: remove it so it cannot
  // throw on later navigations in this script.
  const removeScript = await send('Page.removeScriptToEvaluateOnNewDocument', {
    identifier: addScript.result.identifier,
  });
  if (removeScript.result === undefined) {
    fail(`removeScriptToEvaluateOnNewDocument succeeds: ${JSON.stringify(removeScript)}`);
  }

  // (g) external-script throw — the event URL is the script URL.
  await navigate(`${fixtureUrl}ext`);
  events = await drain();
  eq(exceptionsWith(events, 'ext-boom').length, 1, '(g) one exceptionThrown for the external-script throw');
  eq(
    exceptionsWith(events, 'ext-boom')[0].exceptionDetails.url,
    `${fixtureUrl}ext.js`,
    '(g) event URL is the throwing script URL',
  );

  // (h) Runtime.callFunctionOn throw: result AND one event.
  const beforeCall = exceptionEvents.length;
  const callThrow = await send('Runtime.callFunctionOn', {
    functionDeclaration: "function () { throw new Error('call-boom'); }",
    returnByValue: true,
  });
  if (callThrow.error) fail(`throwing callFunctionOn errored: ${JSON.stringify(callThrow.error)}`);
  ok(callThrow.result?.exceptionDetails !== undefined, '(h) callFunctionOn result carries exceptionDetails');
  ok(
    callThrow.result.exceptionDetails.exception.description.includes('call-boom'),
    '(h) callFunctionOn result description carries the message',
  );
  events = await drain();
  eq(events.length - beforeCall, 1, '(h) exactly one new exceptionThrown for the callFunctionOn throw');
  ok(
    exceptionsWith(events, 'call-boom').length === 1,
    '(h) callFunctionOn event description carries the message',
  );

  // (f, part 2) dedup across the whole run: every error exactly
  // once, and exceptionIds strictly increase (one process-wide
  // counter, a fresh id per throw).
  for (const needle of ['bundle-boom', 'eval-boom', 'timer-boom', 'init-boom', 'ext-boom', 'call-boom']) {
    eq(exceptionsWith(exceptionEvents, needle).length, 1, `(f) ${needle} delivered exactly once`);
  }
  const ids = exceptionEvents.map((p) => p.exceptionDetails.exceptionId);
  ok(ids.length === 6, '(f) six exception events in total');
  ok(ids.every((v) => Number.isInteger(v) && v >= 1), '(i) exceptionIds are positive integers');
  ok(ids.every((v, i) => i === 0 || v > ids[i - 1]), '(i) exceptionIds strictly increase');

  // Console events are untouched by M96 (no consoleAPICalled
  // was produced anywhere above — nothing logged).
  eq(consoleEvents.length, 0, 'no consoleAPICalled events were produced');

  console.error('[cdp-exceptions] ALL OK (35 assertions)');
  server.kill('SIGTERM');
  fixture.close();
  ws.close();
  process.exit(0);
} catch (e) {
  fail(`unexpected error: ${e?.stack ?? e}`);
}
