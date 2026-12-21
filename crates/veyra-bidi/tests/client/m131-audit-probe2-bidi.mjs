// M139 item-4 AUDIT probe part 2: what is the `.stack` of a
// module-thrown Error, and what does a module throw look like
// from inside JS? Runs against the UNMODIFIED tree.
import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const WebSocket = require('ws');

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/err.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw new Error('mod-boom');\n");
  } else if (url.pathname === '/err2.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("function f() { throw new Error('deep-boom'); }\nf();\n");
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
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    }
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

  const evalValue = async (expression, awaitPromise = false) => {
    const r = expectSuccess(
      await call('script.evaluate', { expression, target: { context: ctx }, awaitPromise }),
      `script.evaluate ${expression}`,
    );
    return r;
  };

  // What does the caught reason's .stack look like from JS?
  let r = await evalValue(
    `import('${fixtureUrl}err.mjs').catch(e => 'STACK[' + String(e.stack) + '] MSG[' + e.message + '] NAME[' + e.name + ']')`,
    true,
  );
  console.log('module-Error caught from JS:', JSON.stringify(r));

  r = await evalValue(
    `import('${fixtureUrl}err2.mjs').catch(e => 'STACK[' + String(e.stack) + ']')`,
    true,
  );
  console.log('module-Error(deep) caught from JS:', JSON.stringify(r));

  // Same throw, but in the MAIN realm (classic eval) — control.
  r = await evalValue(`(function(){ try { throw new Error('main-boom'); } catch(e) { return 'STACK[' + String(e.stack) + ']'; } })()`);
  console.log('main-realm Error .stack:', JSON.stringify(r));

  // Direct (non-eval) module import throw — exceptionDetails again, plus the raw result.
  r = await evalValue(`import('${fixtureUrl}err.mjs')`, true);
  console.log('module-Error uncaught exceptionDetails:', JSON.stringify(r));

  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  console.error(`PROBE ERROR: ${e.message}\nserver stdout: ${serverOut}\nstderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
}
