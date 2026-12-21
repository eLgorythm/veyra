// M98 gate: the `browsingContext.navigationCommitted` event
// itself, proven over a raw-WS BiDi connection (no Puppeteer
// client — the Puppeteer scripts prove the client works, this
// one proves the event). Subscribes to `browsingContext`,
// navigates a local fixture through a redirect, and asserts:
//
//   (1) `navigationCommitted` arrives with `navigation` equal
//       to the navigate result's `navigation` id and the right
//       `context`;
//   (2) ordering `navigationStarted` < `navigationCommitted` <
//       `domContentLoaded` < `load` in the received stream;
//   (3) the committed `url` is the FINAL url (post-redirect);
//   (4) a same-document `history.pushState` emits
//       `historyUpdated` with `navigation: null` and NO
//       `navigationCommitted`;
//   (5) a failed navigation (unresolvable host) emits
//       `navigationStarted` but NO `navigationCommitted`.
//
// Strict: any step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary. The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
//
// Usage: node raw-navigation-committed-bidi.mjs
// Exit code 0 = every assertion passed.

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

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    if (req.url === '/redir') {
      res.writeHead(302, { location: '/final' });
      res.end();
      return;
    }
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const port = fixture.address().port;
  const redirUrl = `http://127.0.0.1:${port}/redir`;
  const finalUrl = `http://127.0.0.1:${port}/final`;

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
  console.error(`[raw-navigation-committed] server at ${wsUrl}, fixture at ${redirUrl}`);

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

  // Wait until `predicate(events)` is true, polling every
  // 25 ms for up to 5 s. The BiDi connection drains events
  // after the command reply, so a plain sleep after the call
  // is not enough — poll for the events themselves.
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

  const byMethod = (method) => events.filter((e) => e.method === method);
  const forNav = (method, navId) =>
    byMethod(method).filter((e) => e.params?.navigation === navId);

  try {
    expectSuccess(await call('session.status'), 'session.status');
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const created = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    );
    const context = created.context;
    expectSuccess(await call('session.subscribe', { events: ['browsingContext'] }), 'session.subscribe');

    // (1)–(3): navigate through the redirect.
    const nav = expectSuccess(
      await call('browsingContext.navigate', { context, url: redirUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );
    const navId = nav.navigation;
    if (typeof navId !== 'string' || navId === '') {
      fail(`navigate returned no navigation id: ${JSON.stringify(nav)}`);
    }
    if (nav.url !== finalUrl) {
      fail(`navigate returned url ${JSON.stringify(nav.url)}, expected ${finalUrl}`);
    }
    await waitForEvents(
      () =>
        forNav('browsingContext.navigationStarted', navId).length === 1 &&
        forNav('browsingContext.navigationCommitted', navId).length === 1 &&
        forNav('browsingContext.domContentLoaded', navId).length === 1 &&
        forNav('browsingContext.load', navId).length === 1,
      'navigation event quartet',
    );
    const committed = forNav('browsingContext.navigationCommitted', navId)[0];
    if (committed.params.context !== context) {
      fail(`committed context ${JSON.stringify(committed.params.context)}, expected ${context}`);
    }
    if (committed.params.url !== finalUrl) {
      fail(`committed url ${JSON.stringify(committed.params.url)}, expected final ${finalUrl}`);
    }
    // (2): causal order in the received stream.
    const idx = (method) => events.findIndex((e) => e.method === method && e.params?.navigation === navId);
    const order = [
      idx('browsingContext.navigationStarted'),
      idx('browsingContext.navigationCommitted'),
      idx('browsingContext.domContentLoaded'),
      idx('browsingContext.load'),
    ];
    if (!(order[0] < order[1] && order[1] < order[2] && order[2] < order[3])) {
      fail(`event order wrong: Started < Committed < DCL < load expected, got indices ${order}`);
    }
    console.error('[raw-navigation-committed] (1)–(3) OK: committed matches navigate id, final url, order');

    // (4): same-document pushState — historyUpdated with
    // navigation null, and NO new navigationCommitted.
    const committedBefore = byMethod('browsingContext.navigationCommitted').length;
    const pushed = expectSuccess(
      await call('script.evaluate', {
        expression: "history.pushState({}, '', '/pushed'); 'pushed'",
        target: { context },
      }),
      'script.evaluate (pushState)',
    );
    if (pushed.result?.value !== 'pushed') {
      fail(`pushState evaluate returned ${JSON.stringify(pushed.result)}`);
    }
    await waitForEvents(
      () =>
        byMethod('browsingContext.historyUpdated').some((e) =>
          typeof e.params?.url === 'string' && e.params.url.endsWith('/pushed'),
        ),
      'historyUpdated for pushState',
    );
    const historyUpdated = byMethod('browsingContext.historyUpdated').find((e) =>
      e.params?.url?.endsWith('/pushed'),
    );
    if (historyUpdated.params.navigation !== null) {
      fail(`historyUpdated navigation ${JSON.stringify(historyUpdated.params.navigation)}, expected null`);
    }
    if (byMethod('browsingContext.navigationCommitted').length !== committedBefore) {
      fail('pushState produced a navigationCommitted event');
    }
    console.error('[raw-navigation-committed] (4) OK: pushState → historyUpdated (navigation null), no Committed');

    // (5): failed navigation — Started, but NO Committed.
    const failedUrl = 'http://nonexistent.invalid/';
    const failedReply = await call('browsingContext.navigate', { context, url: failedUrl, wait: 'complete' });
    if (failedReply.type !== 'error') {
      fail(`failed navigate unexpectedly succeeded: ${JSON.stringify(failedReply)}`);
    }
    await waitForEvents(
      () => byMethod('browsingContext.navigationStarted').some((e) => e.params?.url === failedUrl),
      'navigationStarted for the failed navigation',
    );
    if (byMethod('browsingContext.navigationCommitted').length !== committedBefore) {
      fail('failed navigation produced a navigationCommitted event');
    }
    console.error('[raw-navigation-committed] (5) OK: failed navigation → Started, no Committed');

    expectSuccess(await call('browser.close'), 'browser.close');
    console.log(JSON.stringify({ ok: true, navigation: navId, committedUrl: finalUrl }));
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
  console.error(`[raw-navigation-committed] FAILED: ${err.message}`);
  process.exit(1);
});
