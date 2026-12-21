// M139 item-4 AUDIT probe (not a gate): what position, if any,
// does Boa/Veyra report for (a) a page <script> with a syntax
// error, (b) a module that throws `new Error`, (c) a module that
// throws a primitive. Runs against the UNMODIFIED tree.
// Prints raw observations; exits 0 always (no assertions).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const WebSocket = require('ws');

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Inline script: line 1 empty, line 2 empty, line 3 is the syntax
// error (`const x = ;`). If Boa reports a position it should be
// script line 3.
const pageParseHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body><div id="t">ok</div>' +
  '<script>\n\nconst x = ;\n</script>' +
  '</body></html>';
const pageThrowHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body><div id="t">ok</div>' +
  '<script>\nthrow new Error(\'page-boom\');\n</script>' +
  '</body></html>';
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page-parse') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageParseHtml);
  } else if (url.pathname === '/page-throw') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageThrowHtml);
  } else if (url.pathname === '/err.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw new Error('mod-boom');\n");
  } else if (url.pathname === '/prim.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw 'prim-reason';\n");
  } else {
    res.writeHead(404);
    res.end();
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const wsUrl = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its ws URL in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

try {
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  const logEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'log.entryAdded') logEvents.push(value.params);
  });
  const call = (method, params) =>
    new Promise((resolve, reject) => {
      const mid = ++id;
      pending.set(mid, resolve);
      ws.send(JSON.stringify({ id: mid, method, params }));
      setTimeout(() => reject(new Error(`TIMEOUT ${method} after 10s`)), 10_000);
    });
  const expectSuccess = (reply, method) => {
    if (reply.type !== 'success') {
      console.error(`FAIL: ${method} failed: ${JSON.stringify(reply)}`);
      process.exit(1);
    }
    return reply.result;
  };

  expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
  const ctx = expectSuccess(
    await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
    'browsingContext.create',
  ).context;
  expectSuccess(await call('session.subscribe', { events: ['log.entryAdded'] }), 'session.subscribe');

  const evalThrow = async (expression, awaitPromise = false) => {
    const r = expectSuccess(
      await call('script.evaluate', { expression, target: { context: ctx }, awaitPromise }),
      `script.evaluate ${expression}`,
    );
    if (r.type !== 'exception') return { note: 'did NOT throw', raw: r };
    return r.exceptionDetails;
  };

  // (a) page <script> syntax error on script line 3.
  const beforeParse = logEvents.length;
  expectSuccess(
    await call('browsingContext.navigate', { context: ctx, url: `${fixtureUrl}page-parse`, wait: 'complete' }),
    'navigate /page-parse',
  );
  await sleep(600);
  console.log('A page-parse log events:', JSON.stringify(logEvents.slice(beforeParse), null, 2));

  // (D) control: page-script throw.
  const beforeThrow = logEvents.length;
  expectSuccess(
    await call('browsingContext.navigate', { context: ctx, url: `${fixtureUrl}page-throw`, wait: 'complete' }),
    'navigate /page-throw',
  );
  await sleep(600);
  console.log('D page-throw log events:', JSON.stringify(logEvents.slice(beforeThrow), null, 2));

  // (b) module throwing new Error.
  const dErr = await evalThrow(`import('${fixtureUrl}err.mjs')`, true);
  console.log('B module-Error exceptionDetails:', JSON.stringify(dErr));

  // (c) module throwing a primitive.
  const dPrim = await evalThrow(`import('${fixtureUrl}prim.mjs')`, true);
  console.log('C module-primitive exceptionDetails:', JSON.stringify(dPrim));

  // (e) direct eval SyntaxError for comparison (M131 check 6 shape).
  const dEval = await evalThrow("eval('{{{')");
  console.log('E eval-SyntaxError exceptionDetails:', JSON.stringify(dEval));

  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  console.error(`PROBE ERROR: ${e.message}\nserver stdout: ${serverOut}\nstderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
}
