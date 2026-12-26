// Gate 1 (M108): raw-WS BiDi — `script.addPreloadScript` `contexts`
// scoping + the evaluate-then-call contract, proven without a
// Puppeteer client (the Puppeteer script proves the client works,
// this one proves the command, the scoping, and the wire shape).
//
// Assertions (9):
//   (1) `addPreloadScript` with `contexts: [A]` → success + script id.
//   (2) The scoped script runs on A's next load (evaluate → 7).
//   (3) It does NOT leak to a second context B (evaluate → undefined).
//   (4) A global script runs on B's next load too (evaluate → 8).
//   (5) `removePreloadScript` stops the scoped script on A, while
//       the global script keeps running (targeted removal).
//   (6) A BiDi-registered arrow function is EVALUATED and then
//       CALLED on the next load (evaluate → 42).
//   (7) A bare statement still executes as a classic script
//       (evaluate → 3) — the M96 shape.
//   (8) A throwing bare statement (`throw new Error('init-boom')`,
//       the M96 case (d) shape) produces exactly ONE `log.entryAdded`
//       of type "javascript", level "error", with a positive integer
//       timestamp and source realm/context strings naming the tab.
//   (9) Validation errors: unknown context → `no such browsing
//       context`; empty `contexts` → `invalid argument`; non-string
//       entry → `invalid argument`; `sandbox` → `unsupported
//       operation`; non-empty `arguments` → `unsupported operation`;
//       `contexts` + `userContexts` → `invalid argument`;
//       `userContext: "default"` → accepted (global);
//       `userContext: "other"` → `no such browsing context`;
//       `removePreloadScript` with an unknown id → `no such script`.
//
// Strict: any step failing exits non-zero with the error on
// stderr. The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
//
// Usage: node raw-preload-contexts-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra Preload Contexts Fixture</title>' +
  '<body style="margin:0"><div id="x">x</div></body>';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const port = fixture.address().port;
  const pageUrl = `http://127.0.0.1:${port}/page`;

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
  console.error(`[raw-preload-contexts] server at ${wsUrl}, fixture at ${pageUrl}`);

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
      fail(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  function expectError(reply, method, error) {
    if (reply.type !== 'error' || reply.error !== error) {
      fail(`${method} expected error ${JSON.stringify(error)}, got ${JSON.stringify(reply)}`);
    }
  }

  async function waitForEvents(predicate, what) {
    const deadline = Date.now() + 5000;
    for (;;) {
      if (predicate(events)) return;
      if (Date.now() > deadline) {
        fail(`${what} did not arrive; got: ${JSON.stringify(events.map((e) => e.method))}`);
      }
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
  }

  const logEntries = (needle) =>
    events
      .filter((e) => e.method === 'log.entryAdded')
      .map((e) => e.params)
      .filter((p) => (p.text ?? '').includes(needle));

  async function evalOn(context, expression) {
    const r = expectSuccess(
      await call('script.evaluate', {
        expression,
        target: { context },
        awaitPromise: false,
      }),
      `script.evaluate ${expression} on ${context}`,
    );
    return r.result;
  }

  try {
    expectSuccess(await call('session.status'), 'session.status');
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const createdA = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create (A)',
    );
    const ctxA = createdA.context;
    const createdB = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create (B)',
    );
    const ctxB = createdB.context;
    if (ctxA === ctxB) fail(`two tabs got the same context id: ${ctxA}`);
    expectSuccess(
      await call('session.subscribe', { events: ['log.entryAdded'] }),
      'session.subscribe',
    );

    // (1): scoped add succeeds and returns a script id.
    const scoped = expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: 'globalThis.__scoped = 7;',
        contexts: [ctxA],
      }),
      'script.addPreloadScript (scoped)',
    );
    if (typeof scoped.script !== 'string' || scoped.script.length === 0) {
      fail(`scoped add returned no script id: ${JSON.stringify(scoped)}`);
    }
    console.error('[raw-preload-contexts] (1) OK: scoped add returns a script id');

    // (2): the scoped script runs on A's next load.
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxA, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (A)',
    );
    const onA = await evalOn(ctxA, 'globalThis.__scoped');
    if (onA?.value !== 7) fail(`(2) expected __scoped 7 on A, got ${JSON.stringify(onA)}`);
    console.error('[raw-preload-contexts] (2) OK: scoped script runs on A');

    // (3): it does not leak to B.
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxB, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (B)',
    );
    const onB = await evalOn(ctxB, 'globalThis.__scoped');
    if (onB?.type !== 'undefined') fail(`(3) expected __scoped undefined on B, got ${JSON.stringify(onB)}`);
    console.error('[raw-preload-contexts] (3) OK: scoped script does not leak to B');

    // (4): a global script runs on B's next load too.
    const global = expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: 'globalThis.__glob = 8;',
      }),
      'script.addPreloadScript (global)',
    );
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxB, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (B, global)',
    );
    const globB = await evalOn(ctxB, 'globalThis.__glob');
    if (globB?.value !== 8) fail(`(4) expected __glob 8 on B, got ${JSON.stringify(globB)}`);
    console.error('[raw-preload-contexts] (4) OK: global script runs on B');

    // (5): removal stops the scoped script on A; the global keeps running.
    expectSuccess(
      await call('script.removePreloadScript', { script: scoped.script }),
      'script.removePreloadScript (scoped)',
    );
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxA, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (A, after removal)',
    );
    const afterRemove = await evalOn(ctxA, 'globalThis.__scoped');
    if (afterRemove?.type !== 'undefined') {
      fail(`(5) expected __scoped undefined on A after removal, got ${JSON.stringify(afterRemove)}`);
    }
    const globA = await evalOn(ctxA, 'globalThis.__glob');
    if (globA?.value !== 8) fail(`(5) expected __glob 8 on A after removal, got ${JSON.stringify(globA)}`);
    console.error('[raw-preload-contexts] (5) OK: removal is targeted');

    // (6): a BiDi-registered arrow function is evaluated and CALLED.
    expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: '() => { globalThis.__arrow = 42; }',
      }),
      'script.addPreloadScript (arrow)',
    );
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxA, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (A, arrow)',
    );
    const arrow = await evalOn(ctxA, 'globalThis.__arrow');
    if (arrow?.value !== 42) fail(`(6) expected __arrow 42 on A, got ${JSON.stringify(arrow)}`);
    console.error('[raw-preload-contexts] (6) OK: BiDi arrow is invoked');

    // (7): a bare statement still executes as a classic script.
    expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: 'globalThis.__bare = 3;',
      }),
      'script.addPreloadScript (bare)',
    );
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxA, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (A, bare)',
    );
    const bare = await evalOn(ctxA, 'globalThis.__bare');
    if (bare?.value !== 3) fail(`(7) expected __bare 3 on A, got ${JSON.stringify(bare)}`);
    console.error('[raw-preload-contexts] (7) OK: bare statement executes');

    // (8): a throwing bare statement (the M96 case (d) shape)
    // produces exactly ONE javascript log.entryAdded.
    const boom = expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: "throw new Error('init-boom');",
      }),
      'script.addPreloadScript (throwing)',
    );
    expectSuccess(
      await call('browsingContext.navigate', { context: ctxA, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (A, throwing)',
    );
    await waitForEvents(() => logEntries('init-boom').length >= 1, 'log.entryAdded for init-boom');
    await sleep(300);
    const booms = logEntries('init-boom');
    if (booms.length !== 1) fail(`(8) expected exactly 1 log entry for init-boom, got ${booms.length}: ${JSON.stringify(booms)}`);
    const entry = booms[0];
    if (entry.type !== 'javascript') fail(`(8) expected type "javascript", got ${JSON.stringify(entry.type)}`);
    if (entry.level !== 'error') fail(`(8) expected level "error", got ${JSON.stringify(entry.level)}`);
    if (typeof entry.timestamp !== 'number' || entry.timestamp <= 0 || !Number.isInteger(entry.timestamp)) {
      fail(`(8) expected a positive integer timestamp, got ${JSON.stringify(entry.timestamp)}`);
    }
    if (typeof entry.source?.realm !== 'string' || entry.source?.context !== ctxA) {
      fail(`(8) expected source realm string + context ${ctxA}, got ${JSON.stringify(entry.source)}`);
    }
    console.error('[raw-preload-contexts] (8) OK: throwing preload → exactly one javascript log entry');
    expectSuccess(
      await call('script.removePreloadScript', { script: boom.script }),
      'script.removePreloadScript (throwing)',
    );

    // (9): validation errors.
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        contexts: ['99999'],
      }),
      'addPreloadScript (unknown context)',
      'no such browsing context',
    );
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        contexts: [],
      }),
      'addPreloadScript (empty contexts)',
      'invalid argument',
    );
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        contexts: [true],
      }),
      'addPreloadScript (non-string entry)',
      'invalid argument',
    );
    // M111 Tier 2: a string `sandbox` is now ACCEPTED (sandboxed
    // preload scripts run eagerly in that realm on the next load);
    // only the empty string is still `invalid argument`.
    expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        sandbox: 's1',
      }),
      'addPreloadScript (sandbox)',
    );
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        arguments: [{ type: 'string', value: 'a' }],
      }),
      'addPreloadScript (arguments)',
      // M245: non-channel argument is invalid argument now
      // (one channel argument registers for script.message).
      'invalid argument',
    );
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        contexts: [ctxA],
        userContexts: ['default'],
      }),
      'addPreloadScript (contexts + userContexts)',
      'invalid argument',
    );
    // Singular `userContext`: "default" is accepted (global),
    // unknown ids are `no such user context` (M204 M17: real
    // user contexts are validated against the registry).
    const ucDefault = expectSuccess(
      await call('script.addPreloadScript', {
        functionDeclaration: 'globalThis.__uc = 1;',
        userContext: 'default',
      }),
      'addPreloadScript (userContext default)',
    );
    expectError(
      await call('script.addPreloadScript', {
        functionDeclaration: '1;',
        userContext: 'other',
      }),
      'addPreloadScript (userContext other)',
      'no such user context',
    );
    // Unknown script id → `no such script` (existing behavior).
    expectError(
      await call('script.removePreloadScript', { script: 'no-such-script' }),
      'removePreloadScript (unknown id)',
      'no such script',
    );
    console.error('[raw-preload-contexts] (9) OK: all validation errors');
    expectSuccess(
      await call('script.removePreloadScript', { script: ucDefault.script }),
      'script.removePreloadScript (userContext default)',
    );
    expectSuccess(
      await call('script.removePreloadScript', { script: global.script }),
      'script.removePreloadScript (global)',
    );
  } finally {
    ws.close();
    server.kill();
    fixture.close();
  }
}

let code = 0;
try {
  await main();
} catch (e) {
  console.error(`[raw-preload-contexts] FAIL: ${e.message}`);
  code = 1;
}
process.exit(code);
