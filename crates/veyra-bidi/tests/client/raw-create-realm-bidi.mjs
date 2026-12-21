// Gate 1 (M107): raw-WS BiDi — `script.createRealm` + the
// sandboxed `realmCreated` lifecycle, proven without a
// Puppeteer client (the Puppeteer script proves the client
// works, this one proves the command and the event order).
//
// Assertions:
//   (1) `script.createRealm` {type: "window", context,
//       sandbox: "s1"} → {"realm": "realm-<tab>-1"}-shaped id.
//   (2) `script.getRealms` lists it with `sandbox: "s1"`.
//   (3) `script.evaluate` with target {context, sandbox: "s1"}
//       works (returns the evaluated value).
//   (4) Duplicate `createRealm` with sandbox "s1" returns the
//       SAME realm id.
//   (5) `createRealm` {type: "window", context} (no sandbox) →
//       `invalid argument`.
//   (6) `createRealm` {type: "dedicated-worker", ...} →
//       `unsupported operation`.
//   (7) `createRealm` with an unknown context → `no such
//       browsing context`.
//   (8) Learned sandbox: evaluate with a FRESH sandbox name
//       "s2" (never created) works AND a `script.realmCreated`
//       with `sandbox: "s2"` arrives with the response's events.
//   (9) Subscribe to the `script` module, navigate, assert the
//       event order: `realmDestroyed`(default) →
//       `realmCreated`(default) → `realmDestroyed`(`s1`) →
//       `realmCreated`(`s1`, sandbox name + new origin).
//
// Strict: any step failing exits non-zero with the error on
// stderr. The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
//
// Usage: node raw-create-realm-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra CreateRealm Fixture</title>' +
  '<body style="margin:0"><div id="x">x</div></body>';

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
  const page2Url = `http://127.0.0.1:${port}/page2`;
  const origin = `http://127.0.0.1:${port}`;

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
  console.error(`[raw-create-realm] server at ${wsUrl}, fixture at ${pageUrl}`);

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

  // Wait until `predicate(events)` is true, polling every
  // 25 ms for up to 5 s. The BiDi connection sends a
  // command's events right after its reply, and broadcast
  // events drain after the command — a plain sleep after the
  // call is not enough, poll for the events themselves.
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

  const realmCreated = (sandbox) =>
    events.filter(
      (e) => e.method === 'script.realmCreated' && (sandbox === undefined || e.params?.sandbox === sandbox),
    );

  try {
    expectSuccess(await call('session.status'), 'session.status');
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const created = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    );
    const context = created.context;
    expectSuccess(await call('session.subscribe', { events: ['script', 'browsingContext'] }), 'session.subscribe');
    // M204 A200-M18: establish the document first. A fresh
    // tab's initial about:blank load burst can land after
    // createRealm, and realm ids now rotate on it (destroy+
    // create with fresh ids) — duplicate createRealm must be
    // measured within one document, so navigate + drain the
    // load before creating realms.
    expectSuccess(
      await call('browsingContext.navigate', { context, url: 'about:blank', wait: 'complete' }),
      'browsingContext.navigate (establish)',
    );
    await waitForEvents(
      () => events.some((e) => e.method === 'browsingContext.load' && e.params?.context === context),
      'initial load drained',
    );

    // (1): createRealm returns a `realm-<tab>-1`-shaped id.
    const s1 = expectSuccess(
      await call('script.createRealm', { type: 'window', context, sandbox: 's1' }),
      'script.createRealm (s1)',
    );
    const s1Realm = s1.realm;
    if (typeof s1Realm !== 'string' || !/^realm-\d+-1$/.test(s1Realm)) {
      fail(`createRealm returned unexpected realm id: ${JSON.stringify(s1Realm)}`);
    }
    console.error(`[raw-create-realm] (1) OK: createRealm → ${s1Realm}`);

    // (2): getRealms lists it with the sandbox field.
    const realms = expectSuccess(
      await call('script.getRealms', { context }),
      'script.getRealms',
    ).realms;
    const s1Entry = realms.find((r) => r.realm === s1Realm);
    if (!s1Entry || s1Entry.sandbox !== 's1' || s1Entry.type !== 'window' || s1Entry.context !== context) {
      fail(`getRealms has no s1 entry: ${JSON.stringify(realms)}`);
    }
    const defaultEntry = realms.find((r) => !('sandbox' in r) && r.type === 'window');
    if (!defaultEntry || 'sandbox' in defaultEntry) {
      fail(`getRealms default entry wrong: ${JSON.stringify(realms)}`);
    }
    console.error('[raw-create-realm] (2) OK: getRealms lists s1 with sandbox field, default without');

    // (3): evaluate with the sandbox target works.
    const evalS1 = expectSuccess(
      await call('script.evaluate', {
        expression: '1 + 1',
        target: { context, sandbox: 's1' },
      }),
      'script.evaluate (s1)',
    );
    if (evalS1.result?.value !== 2) {
      fail(`evaluate with s1 target returned ${JSON.stringify(evalS1.result)}`);
    }
    console.error('[raw-create-realm] (3) OK: evaluate with sandbox target returns 2');

    // (4): duplicate createRealm returns the SAME id.
    const dup = expectSuccess(
      await call('script.createRealm', { type: 'window', context, sandbox: 's1' }),
      'script.createRealm duplicate (s1)',
    );
    if (dup.realm !== s1Realm) {
      fail(`duplicate createRealm returned ${JSON.stringify(dup.realm)}, expected ${s1Realm}`);
    }
    console.error('[raw-create-realm] (4) OK: duplicate createRealm returns the same id');

    // (5): window without a sandbox → invalid argument.
    expectError(
      await call('script.createRealm', { type: 'window', context }),
      'script.createRealm (no sandbox)',
      'invalid argument',
    );
    console.error('[raw-create-realm] (5) OK: window without sandbox → invalid argument');

    // (6): dedicated-worker → unsupported operation.
    expectError(
      await call('script.createRealm', { type: 'dedicated-worker', context }),
      'script.createRealm (dedicated-worker)',
      'unsupported operation',
    );
    console.error('[raw-create-realm] (6) OK: dedicated-worker → unsupported operation');

    // (7): unknown context → no such browsing context.
    expectError(
      await call('script.createRealm', { type: 'window', context: '999999', sandbox: 's1' }),
      'script.createRealm (unknown context)',
      'no such browsing context',
    );
    console.error('[raw-create-realm] (7) OK: unknown context → no such browsing context');

    // (8): learned sandbox — a FRESH name works, and its
    // realmCreated arrives with the response's events.
    const evalS2 = expectSuccess(
      await call('script.evaluate', {
        expression: '2 + 2',
        target: { context, sandbox: 's2' },
      }),
      'script.evaluate (fresh s2)',
    );
    if (evalS2.result?.value !== 4) {
      fail(`evaluate with fresh s2 target returned ${JSON.stringify(evalS2.result)}`);
    }
    await waitForEvents(() => realmCreated('s2').length >= 1, 'realmCreated for learned s2');
    const s2Created = realmCreated('s2')[0];
    if (!/^realm-\d+-2$/.test(s2Created.params.realm)) {
      fail(`learned s2 realm id wrong: ${JSON.stringify(s2Created.params.realm)}`);
    }
    console.error(`[raw-create-realm] (8) OK: learned sandbox s2 works, realmCreated → ${s2Created.params.realm}`);

    // (9): navigate and assert the event order — the default
    // pair first, then the s1 pair, with the new origin. The
    // tab starts blank, so navigate once to establish the
    // document, then assert on the SECOND navigation (the one
    // that recreates the contexts).
    expectSuccess(
      await call('browsingContext.navigate', { context, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate (page)',
    );
    // Parent fix (M107 §7.4): the first navigation's realm
    // events drain AFTER the navigate reply (see the
    // `waitForEvents` comment above), so `mark` taken here
    // can straddle that navigation's batch — under load the
    // default pair lands before `mark` and the sandbox pairs
    // after it, and step (9) then reads the first
    // navigation's trailing s1 pair as the second
    // navigation's first pair. Drain the first navigation's
    // batch first: s2 is last in registration order, so its
    // `realmCreated` (with the new origin) is the last event
    // of the batch. Only then is `mark` safe.
    await waitForEvents(
      () => realmCreated('s2').some((e) => e.params?.origin === origin),
      'first navigation realm pairs drained',
    );
    const mark = events.length;
    const nav = expectSuccess(
      await call('browsingContext.navigate', { context, url: page2Url, wait: 'complete' }),
      'browsingContext.navigate (page2)',
    );
    if (nav.url !== page2Url) {
      fail(`navigate returned url ${JSON.stringify(nav.url)}, expected ${page2Url}`);
    }
    await waitForEvents(() => {
      const after = events.slice(mark);
      const methods = after.map((e) => e.method);
      const i0 = methods.indexOf('script.realmDestroyed');
      if (i0 < 0) return false;
      return (
        methods[i0 + 1] === 'script.realmCreated' &&
        methods[i0 + 2] === 'script.realmDestroyed' &&
        methods[i0 + 3] === 'script.realmCreated'
      );
    }, 'navigation realm destroy+create pairs');
    const after = events.slice(mark);
    const i0 = after.findIndex((e) => e.method === 'script.realmDestroyed');
    const [d0, c0, d1, c1] = after.slice(i0, i0 + 4);
    // M204 A200-M18: ids rotate per navigation — destroyed
    // names the previous document's realm, created a fresh
    // generation-suffixed one.
    if (!new RegExp(`^realm-${context}g\\d+$`).test(d0.params.realm)) {
      fail(`first realmDestroyed is ${JSON.stringify(d0.params.realm)}, expected realm-${context}g<N>`);
    }
    if (c0.params.realm === d0.params.realm || !new RegExp(`^realm-${context}g\\d+$`).test(c0.params.realm) || c0.params.origin !== origin) {
      fail(`default realmCreated wrong: ${JSON.stringify(c0.params)}`);
    }
    if ('sandbox' in c0.params) {
      fail(`default realmCreated carries a sandbox field: ${JSON.stringify(c0.params)}`);
    }
    if (d1.params.realm === s1Realm || !new RegExp(`^realm-${context}-\\d+$`).test(d1.params.realm)) {
      fail(`second realmDestroyed is ${JSON.stringify(d1.params.realm)}, expected a rotated s1 id`);
    }
    if (c1.params.realm === d1.params.realm || c1.params.sandbox !== 's1' || c1.params.origin !== origin) {
      fail(`s1 realmCreated wrong: ${JSON.stringify(c1.params)}`);
    }
    console.error('[raw-create-realm] (9) OK: order destroyed(default) → created(default) → destroyed(s1) → created(s1)');

    expectSuccess(await call('browser.close'), 'browser.close');
    console.log(JSON.stringify({ ok: true, s1Realm, context }));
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
  console.error(`[raw-create-realm] FAILED: ${err.message}`);
  process.exit(1);
});
