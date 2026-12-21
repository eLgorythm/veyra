// M120 Gate 1 (raw-WS BiDi) — dedicated worker realms at the
// protocol level: `getRealms {type: "dedicated-worker"}` lists
// the worker with `owners: [<window realm>]`, `evaluate` /
// `callFunction` run in the worker realm by `{realm}`, a late
// `session.subscribe` backfills `realmCreated` for live
// workers, `terminate()` emits `realmDestroyed`, and
// `createRealm` with `type: "dedicated-worker"` still refuses
// (workers are created with `new Worker()`, not `createRealm`).
//
// Assertions (6):
//   (getrealms-worker) `getRealms {type:
//        "dedicated-worker"}` lists one entry: `type ===
//        "dedicated-worker"`, `owners === [windowRealm]`,
//        `context === <tab>`.
//   (evaluate-worker-realm) `evaluate {target: {realm}}`
//        returns the worker's mark (42).
//   (callfunction-worker-realm) `callFunction {target:
//        {realm}}` returns 43.
//   (backfill) after unsubscribing from `script` and
//        re-subscribing, the subscribe reply carries one
//        `realmCreated` per live worker (2 workers live).
//   (realm-destroyed) `terminate()` emits a
//        `script.realmDestroyed` for the worker realm, and
//        `getRealms` no longer lists it.
//   (createrealm-worker-rejected) `createRealm {type:
//        "dedicated-worker"}` → `unsupported operation`.
//
// Strict: any step failing exits non-zero with the error on
// stderr. The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
//
// Usage: node raw-worker-realms-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><title>Veyra Worker Realms Fixture</title>' +
  '<body style="margin:0"></body>';
const workerJs =
  'self.__mark = 42;\n' +
  'self.onmessage = (e) => { self.postMessage("echo:" + e.data); };\n';

async function main() {
  const fixture = http.createServer((req, res) => {
    if (req.url === '/w.js') {
      res.writeHead(200, { 'content-type': 'text/javascript' });
      res.end(workerJs);
    } else {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(fixtureHtml);
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const port = fixture.address().port;
  const pageUrl = `http://127.0.0.1:${port}/page`;
  const workerUrl = `http://127.0.0.1:${port}/w.js`;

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
  console.error(`[raw-worker-realms] server at ${wsUrl}, fixture at ${pageUrl}`);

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
  function ok(reply, method) {
    if (reply.type !== 'success') {
      throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }
  const numOf = (remote) => {
    if (remote?.type !== 'number') {
      throw new Error(`expected a number remote value, got ${JSON.stringify(remote)}`);
    }
    return remote.value;
  };

  const failures = [];
  const check = (name, cond, detail = '') => {
    console.error(
      `[raw-worker-realms-bidi] ${cond ? 'PASS' : 'FAIL'} (${name})${detail ? ` ${detail}` : ''}`,
    );
    if (!cond) failures.push(name);
  };

  try {
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    ok(await call('session.subscribe', { events: ['script'] }), 'session.subscribe (script)');
    const tree = ok(await call('browsingContext.create', { type: 'tab', userContext: 'default' }), 'browsingContext.create');
    const ctx = tree.context;
    ok(
      await call('browsingContext.navigate', { context: ctx, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );

    // The window realm id, for the `owners` check — the
    // realm of THIS tab (the server also has its blank
    // default tab, whose realm is a different id).
    const allRealms = ok(await call('script.getRealms', {}), 'script.getRealms (all)');
    const windowRealm = (allRealms.realms ?? []).find(
      (r) => r.type === 'window' && !r.sandbox && r.context === ctx,
    );
    if (!windowRealm) throw new Error(`no window realm in getRealms: ${JSON.stringify(allRealms)}`);
    const windowRealmId = windowRealm.realm;

    // Create the worker in the page; the creation drains after
    // the evaluate returns, so poll `getRealms` for it.
    ok(
      await call('script.evaluate', {
        expression: `window.__w = new Worker(${JSON.stringify(workerUrl)}); 'ok'`,
        target: { context: ctx },
        awaitPromise: false,
      }),
      'script.evaluate (new Worker)',
    );
    let workerRealm = null;
    for (let i = 0; i < 50 && !workerRealm; i++) {
      const listed = ok(
        await call('script.getRealms', { type: 'dedicated-worker' }),
        'script.getRealms (dedicated-worker)',
      );
      workerRealm = (listed.realms ?? []).find((r) => r.context === ctx);
      if (!workerRealm) await sleep(100);
    }
    // (getrealms-worker)
    check(
      'getrealms-worker',
      !!workerRealm &&
        workerRealm.type === 'dedicated-worker' &&
        Array.isArray(workerRealm.owners) &&
        workerRealm.owners.length === 1 &&
        workerRealm.owners[0] === windowRealmId &&
        workerRealm.context === ctx,
      `workerRealm=${JSON.stringify(workerRealm)} windowRealm=${windowRealmId}`,
    );
    if (!workerRealm) throw new Error('no worker realm appeared in getRealms after 5s');
    const workerRealmId = workerRealm.realm;

    // (evaluate-worker-realm)
    const evaled = ok(
      await call('script.evaluate', {
        expression: 'self.__mark',
        target: { realm: workerRealmId },
        awaitPromise: false,
      }),
      'script.evaluate (worker realm)',
    );
    check(
      'evaluate-worker-realm',
      numOf(evaled.result) === 42,
      `result=${JSON.stringify(evaled.result)}`,
    );

    // (callfunction-worker-realm)
    const called = ok(
      await call('script.callFunction', {
        functionDeclaration: '() => self.__mark + 1',
        target: { realm: workerRealmId },
        awaitPromise: false,
      }),
      'script.callFunction (worker realm)',
    );
    check(
      'callfunction-worker-realm',
      numOf(called.result) === 43,
      `result=${JSON.stringify(called.result)}`,
    );

    // (backfill) A second worker, then unsubscribe +
    // re-subscribe: the re-subscribe must emit one
    // `realmCreated` per live worker (2) as separate event
    // messages right after the reply — poll the event list.
    ok(
      await call('script.evaluate', {
        expression: `window.__w2 = new Worker(${JSON.stringify(workerUrl)}); 'ok'`,
        target: { context: ctx },
        awaitPromise: false,
      }),
      'script.evaluate (new Worker 2)',
    );
    let second = null;
    for (let i = 0; i < 50 && !second; i++) {
      const listed = ok(
        await call('script.getRealms', { type: 'dedicated-worker' }),
        'script.getRealms (dedicated-worker, 2nd)',
      );
      second = (listed.realms ?? []).find(
        (r) => r.context === ctx && r.realm !== workerRealmId,
      );
      if (!second) await sleep(100);
    }
    if (!second) throw new Error('second worker realm never appeared in getRealms');
    ok(await call('session.unsubscribe', { events: ['script'] }), 'session.unsubscribe (script)');
    const backfillMark = events.length;
    const resub = await call('session.subscribe', { events: ['script'] });
    ok(resub, 'session.subscribe (script, again)');
    let backfilled = [];
    for (let i = 0; i < 50; i++) {
      backfilled = events.slice(backfillMark).filter(
        (e) => e.method === 'script.realmCreated' && e.params?.type === 'dedicated-worker',
      );
      if (backfilled.length === 2) break;
      await sleep(100);
    }
    check(
      'backfill',
      backfilled.length === 2,
      `backfilled=${backfilled.length} realms=${backfilled.map((e) => e.params?.realm).join(',')}`,
    );

    // (realm-destroyed) Terminate the first worker; its
    // `realmDestroyed` must arrive (as a broadcast event —
    // poll the event list), and `getRealms` must drop it.
    const destroyedMark = events.length;
    ok(
      await call('script.evaluate', {
        expression: 'window.__w.terminate(); "ok"',
        target: { context: ctx },
        awaitPromise: false,
      }),
      'script.evaluate (terminate)',
    );
    let destroyedSeen = false;
    for (let i = 0; i < 50 && !destroyedSeen; i++) {
      destroyedSeen = events
        .slice(destroyedMark)
        .some(
          (e) => e.method === 'script.realmDestroyed' && e.params?.realm === workerRealmId,
        );
      if (!destroyedSeen) await sleep(100);
    }
    const afterDestroy = ok(
      await call('script.getRealms', { type: 'dedicated-worker' }),
      'script.getRealms (after destroy)',
    );
    const stillListed = (afterDestroy.realms ?? []).some((r) => r.realm === workerRealmId);
    check(
      'realm-destroyed',
      destroyedSeen && !stillListed,
      `destroyedSeen=${destroyedSeen} stillListed=${stillListed}`,
    );

    // (createrealm-worker-rejected) `createRealm` cannot make
    // a worker realm.
    const rejected = await call('script.createRealm', {
      type: 'dedicated-worker',
      context: ctx,
    });
    check(
      'createrealm-worker-rejected',
      rejected.type === 'error' &&
        rejected.error === 'unsupported operation' &&
        typeof rejected.message === 'string' &&
        rejected.message.includes('new Worker()'),
      `reply=${JSON.stringify(rejected)}`,
    );

    console.log(
      JSON.stringify({ ok: failures.length === 0, failures, workerRealmId, windowRealmId }),
    );
    if (failures.length > 0) process.exitCode = 1;
  } catch (e) {
    console.error(`[raw-worker-realms-bidi] FAIL: ${e.message}`);
    process.exitCode = 1;
  } finally {
    ws.close();
    server.kill();
    fixture.close();
  }
}

main();
