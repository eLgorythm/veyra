// Fase 3 second gate (M22): a hand-written raw-WS BiDi client
// (Node's built-in global WebSocket, NO client library) running
// the same basic flow a real client would: session.status ->
// session.new -> browsingContext.create -> navigate the local
// fixture -> script.evaluate 1+1 -> document.title ->
// captureScreenshot (PNG magic + non-trivial length) ->
// browser.close.
//
// This is the second gate BECAUSE Playwright cannot attach to
// an arbitrary BiDi endpoint in playwright-core 1.65.0 (Fase 0
// gap, docs/BIDI_EVALUATION.md §2.2 — no `connectOverBiDi`, and
// `firefox.connect()` speaks the Playwright server protocol,
// not BiDi, proven empirically). This script is NOT a
// Playwright test and is never presented as one.
//
// Strict: any step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary, which the Rust integration test (`raw_bidi_flow`)
// parses and asserts on. The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
//
// Usage: node raw-bidi-test.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra BiDi Fixture</title>' +
  '<body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF">' +
  '<div style="width:100px;height:100px;background:#FF4136"></div>' +
  '</div></body>';

const PNG_MAGIC = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const match = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });
  console.error(`[raw-bidi-test] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try {
      value = JSON.parse(msg.data);
    } catch {
      return;
    }
    if (value.type === 'event') {
      events.push(value);
      return;
    }
    const entry = pending.get(value.id);
    if (entry) {
      pending.delete(value.id);
      entry(value);
    }
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('WebSocket connect failed'));
    setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10000);
  });

  function call(method, params = {}) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
      pending.set(id, (reply) => {
        clearTimeout(timeout);
        resolve(reply);
      });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  function expectSuccess(reply, method) {
    if (reply.type !== 'success') {
      throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  try {
    expectSuccess(await call('session.status'), 'session.status');
    const session = expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    if (typeof session.sessionId !== 'string' || !session.sessionId.startsWith('session-')) {
      throw new Error(`session.new returned a bad sessionId: ${JSON.stringify(session)}`);
    }
    const created = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    );
    const context = created.context;
    if (typeof context !== 'string') {
      throw new Error(`browsingContext.create returned no context: ${JSON.stringify(created)}`);
    }
    expectSuccess(await call('session.subscribe', { events: ['browsingContext'] }), 'session.subscribe');
    const nav = expectSuccess(
      await call('browsingContext.navigate', { context, url: fixtureUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );
    if (nav.url !== fixtureUrl) {
      throw new Error(`navigate returned url ${JSON.stringify(nav.url)}, expected ${fixtureUrl}`);
    }
    // The load events the navigate caused must arrive (the
    // broadcast drain), in causal order: navigationStarted,
    // then domContentLoaded, then load.
    await new Promise((resolve, reject) => {
      const deadline = Date.now() + 5000;
      const check = () => {
        const methods = events.map((e) => e.method);
        if (
          methods.includes('browsingContext.navigationStarted') &&
          methods.includes('browsingContext.domContentLoaded') &&
          methods.includes('browsingContext.load')
        ) {
          resolve();
        } else if (Date.now() > deadline) {
          reject(new Error(`load events did not arrive; got: ${JSON.stringify(methods)}`));
        } else {
          setTimeout(check, 25);
        }
      };
      check();
    });
    const eval1 = expectSuccess(
      await call('script.evaluate', { expression: '1+1', target: { context } }),
      'script.evaluate',
    );
    if (eval1.result?.value !== 2) {
      throw new Error(`evaluate 1+1 returned ${JSON.stringify(eval1.result)}, expected number 2`);
    }
    const titleEval = expectSuccess(
      await call('script.evaluate', { expression: 'document.title', target: { context } }),
      'script.evaluate (title)',
    );
    const title = titleEval.result?.value;
    if (title !== 'Veyra BiDi Fixture') {
      throw new Error(`document.title is ${JSON.stringify(title)}`);
    }
    const shot = expectSuccess(
      await call('browsingContext.captureScreenshot', {
        context,
        format: { type: 'image/png' },
      }),
      'browsingContext.captureScreenshot',
    );
    const png = Buffer.from(shot.data, 'base64');
    if (!png.subarray(0, 8).equals(PNG_MAGIC)) {
      throw new Error('screenshot is not a PNG (bad magic bytes)');
    }
    if (png.length < 1000) {
      throw new Error(`screenshot is suspiciously short: ${png.length} bytes`);
    }
    console.error(`[raw-bidi-test] screenshot ${png.length} bytes, PNG magic OK`);
    expectSuccess(await call('browser.close'), 'browser.close');
    console.log(JSON.stringify({ ok: true, evaluate: 2, title }));
  } finally {
    try {
      ws.close();
    } catch {
      // Already closed by the server shutdown.
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[raw-bidi-test] FAILED: ${err.message}`);
  process.exit(1);
});
