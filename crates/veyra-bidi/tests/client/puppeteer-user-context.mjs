// M155 gate: BiDi `userContext` in every payload that carries
// a `context` (W3C BiDi §7.3.3.4, §7.3.3.1, §7.6.3.11 — the
// WPT PR 61830 shape). 12 checks, BiDi-only.
//
// DRIVEN OVER THE RAW WEBSOCKET, not Puppeteer: Puppeteer
// 25.19.0 cannot surface `userContext` from any event (its
// `page.on('request')` / navigation objects carry no such
// field), so asserting the exact wire values needs the wire.
// The transport is the repo's proven raw-WS gate pattern
// (`raw-bidi-test.mjs`: Node's built-in global WebSocket, no
// client library); the filename keeps the `puppeteer-*`
// convention of this dir so the regression globs pick it up.
//
// Every check asserts the EXACT string, never mere presence:
// the named context id is minted by the server (`ctx-N`), so a
// hardcoded `"default"` fails every named check, and a
// hardcoded minted id fails every default check. Check 12
// scans the whole event log for cross-contamination.
//
// Worker realms are NOT checked: live W3C BiDi text (§7.6.3.11,
// read 2026-11-30) gives `DedicatedWorkerRealmInfo` no
// `userContext` field — the worker check from the plan §4 item
// 5 is dropped with that citation (see
// docs/USERCONTEXT_EVALUATION.md §2).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
// The fixture is served from a loopback HTTP server in this
// script (the proven gate pattern — no setContent dependency).
//
// Usage: node puppeteer-user-context.mjs
// Exit 0 = all 12 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>UserContext Fixture</title></head><body>
<p id="hi">hello</p>
</body></html>`;

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok: !!ok, detail: String(detail ?? '') });
  console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
};

async function main() {
  // Fixture server (loopback, ephemeral port). `/data` is the
  // fetch target for the network checks; `/` is the document.
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/data') {
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end('payload');
    } else if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  const fixturePort = await new Promise((resolve) => {
    fixtureServer.listen(0, '127.0.0.1', () => resolve(fixtureServer.address().port));
  });
  const fixtureUrl = `http://127.0.0.1:${fixturePort}/`;

  // A port nothing listens on, for the failing fetch: bind a
  // server, take its port, close it — the port is then refused.
  const closedPort = await new Promise((resolve) => {
    const s = http.createServer();
    s.listen(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const wsUrl = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) { clearTimeout(t); resolve(m[1]); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event') { events.push(value); return; }
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('WebSocket connect failed'));
    setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10_000);
  });

  const call = (method, params = {}) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10_000);
      pending.set(id, (reply) => { clearTimeout(timeout); resolve(reply); });
      ws.send(JSON.stringify({ id, method, params }));
    });
  };
  const ok = (reply, method) => {
    if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    return reply.result;
  };
  // Poll the collected events until `pred` matches or the
  // deadline passes (broadcast events arrive after the command
  // that caused them — the M21 ordering).
  const waitFor = async (pred, what, ms = 5000) => {
    const deadline = Date.now() + ms;
    for (;;) {
      const hit = events.find(pred);
      if (hit) return hit;
      if (Date.now() > deadline) {
        throw new Error(`timed out waiting for ${what}; got: ${JSON.stringify(events.map((e) => e.method))}`);
      }
      await new Promise((r) => setTimeout(r, 25));
    }
  };
  const evs = (method, context) => events.filter((e) => e.method === method
    && (!context || e.params?.context === context));

  try {
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    ok(await call('session.subscribe', { events: ['browsingContext', 'network', 'script'] }),
      'session.subscribe');

    // 1 — create result, default context.
    const defCreated = ok(await call('browsingContext.create', { type: 'tab' }),
      'browsingContext.create (default)');
    const defCtx = defCreated.context;
    check('1-create-default', defCreated.userContext === 'default',
      `userContext=${JSON.stringify(defCreated.userContext)} context=${defCtx}`);

    // 2 — mint a named context, create a tab in it. The id is
    // server-minted (`ctx-N`): the gate reads it and asserts
    // that exact string everywhere below — never a literal.
    const minted = ok(await call('browser.createUserContext', {}), 'browser.createUserContext');
    const uc = minted.userContext;
    const mintedOk = typeof uc === 'string' && uc.length > 0 && uc !== 'default';
    const namedCreated = mintedOk
      ? ok(await call('browsingContext.create', { type: 'tab', userContext: uc }),
        'browsingContext.create (named)')
      : null;
    const namedCtx = namedCreated?.context;
    check('2-create-named', mintedOk && namedCreated?.userContext === uc,
      `minted=${JSON.stringify(uc)} result=${JSON.stringify(namedCreated?.userContext)} context=${namedCtx}`);

    // 3+4 — navigate both tabs; each tab's nav events carry
    // its OWN user context.
    for (const [ctx, want, label] of [[defCtx, 'default', 'default'], [namedCtx, uc, 'named']]) {
      ok(await call('browsingContext.navigate', { context: ctx, url: fixtureUrl, wait: 'complete' }),
        `browsingContext.navigate (${label})`);
    }
    const navMethods = ['browsingContext.navigationStarted', 'browsingContext.domContentLoaded', 'browsingContext.load'];
    for (const m of navMethods) {
      await waitFor((e) => e.method === m && e.params?.context === defCtx, `${m} (default)`);
      await waitFor((e) => e.method === m && e.params?.context === namedCtx, `${m} (named)`);
    }
    const navOk = (ctx, want) => navMethods.every((m) =>
      evs(m, ctx).some((e) => e.params.userContext === want));
    check('3-nav-default', navOk(defCtx, 'default'),
      `started=${JSON.stringify(evs('browsingContext.navigationStarted', defCtx).map((e) => e.params.userContext))} load=${JSON.stringify(evs('browsingContext.load', defCtx).map((e) => e.params.userContext))}`);
    check('4-nav-named', navOk(namedCtx, uc),
      `started=${JSON.stringify(evs('browsingContext.navigationStarted', namedCtx).map((e) => e.params.userContext))} load=${JSON.stringify(evs('browsingContext.load', namedCtx).map((e) => e.params.userContext))}`);

    // 5 — historyUpdated via pushState in the named tab:
    // userContext is the named id, navigation is null. (The
    // evaluate only proves the script ran — whether
    // `location.pathname` reflects pushState is engine
    // behavior outside this milestone; the event is the
    // thing under test.)
    const pushed = ok(await call('script.evaluate', {
      expression: `history.pushState({}, '', '/pushed'); 'pushed'`,
      target: { context: namedCtx },
    }), 'script.evaluate (pushState)');
    const hist = await waitFor((e) => e.method === 'browsingContext.historyUpdated'
      && e.params?.context === namedCtx, 'historyUpdated (named)');
    check('5-history-named', hist.params.userContext === uc && hist.params.navigation === null
      && pushed.result?.value === 'pushed',
      `userContext=${JSON.stringify(hist.params.userContext)} navigation=${JSON.stringify(hist.params.navigation)} eval=${JSON.stringify(pushed.result?.value)}`);

    // 6 — network triplet for a successful fetch in the named tab.
    // (`script.evaluate` does not await promises by default, so
    // the expression returns a plain string — the fetch itself
    // is what the network events observe.)
    const fetched = ok(await call('script.evaluate', {
      expression: `fetch('/data').then(() => {}).catch(() => {}); 'sent'`,
      target: { context: namedCtx },
    }), 'script.evaluate (fetch /data)');
    for (const m of ['network.beforeRequestSent', 'network.responseStarted', 'network.responseCompleted']) {
      await waitFor((e) => e.method === m && e.params?.context === namedCtx
        && e.params?.request?.url?.includes('/data'), `${m} (/data)`);
    }
    const netOk = ['network.beforeRequestSent', 'network.responseStarted', 'network.responseCompleted']
      .every((m) => evs(m, namedCtx)
        .some((e) => e.params?.request?.url?.includes('/data') && e.params.userContext === uc));
    const netDetail = ['network.beforeRequestSent', 'network.responseStarted', 'network.responseCompleted']
      .map((m) => `${m.split('.')[1]}=${JSON.stringify(evs(m, namedCtx).filter((e) => e.params?.request?.url?.includes('/data')).map((e) => e.params.userContext))}`).join(' ');
    check('6-net-ok-named', netOk && fetched.result?.value === 'sent',
      `eval=${JSON.stringify(fetched.result?.value)} ${netDetail}`);

    // 7 — fetchError for a refused fetch in the named tab.
    const failed = ok(await call('script.evaluate', {
      expression: `fetch('http://127.0.0.1:${closedPort}/x').catch(() => {}); 'sent'`,
      target: { context: namedCtx },
    }), 'script.evaluate (fetch closed port)');
    const ferr = await waitFor((e) => e.method === 'network.fetchError'
      && e.params?.context === namedCtx, 'fetchError (named)');
    check('7-net-fail-named', ferr.params.userContext === uc && failed.result?.value === 'sent',
      `userContext=${JSON.stringify(ferr.params.userContext)} eval=${JSON.stringify(failed.result?.value)}`);

    // 8+9 — getRealms: every window realm of each tab carries
    // that tab's own user context (sandbox realm included).
    const sb = ok(await call('script.createRealm',
      { type: 'window', context: namedCtx, sandbox: 'sb1' }), 'script.createRealm (sb1)');
    const sbCreated = await waitFor((e) => e.method === 'script.realmCreated'
      && e.params?.sandbox === 'sb1', 'realmCreated (sandbox sb1)');
    check('11-realm-created-sandbox', sbCreated.params.userContext === uc
      && sbCreated.params.context === namedCtx && sbCreated.params.realm === sb.realm,
      `userContext=${JSON.stringify(sbCreated.params.userContext)} realm=${JSON.stringify(sbCreated.params.realm)}`);
    const realmsNamed = ok(await call('script.getRealms', { context: namedCtx }), 'script.getRealms (named)');
    const realmsDef = ok(await call('script.getRealms', { context: defCtx }), 'script.getRealms (default)');
    const realmsOk = (realms, want) => Array.isArray(realms.realms) && realms.realms.length > 0
      && realms.realms.filter((r) => r.type === 'window')
        .every((r) => r.userContext === want && r.context === (want === uc ? namedCtx : defCtx));
    check('8-realms-named', realmsOk(realmsNamed, uc),
      `realms=${JSON.stringify(realmsNamed.realms?.map((r) => [r.type, r.userContext, r.sandbox ?? null]))}`);
    check('9-realms-default', realmsOk(realmsDef, 'default'),
      `realms=${JSON.stringify(realmsDef.realms?.map((r) => [r.type, r.userContext, r.sandbox ?? null]))}`);

    // 10 — realmCreated on navigation in the named tab (the
    // ContextsRecreated backfill from step 3+4's navigate).
    const rc = evs('script.realmCreated', namedCtx)
      .filter((e) => !e.params?.sandbox);
    check('10-realm-created-named', rc.length > 0 && rc.every((e) => e.params.userContext === uc),
      `count=${rc.length} userContexts=${JSON.stringify(rc.map((e) => e.params.userContext))}`);

    // 12 — discrimination over the whole log: no event from
    // one tab ever carries the other tab's user context — and
    // the log is NOT empty of the field (without that half the
    // check would pass vacuously on a binary that never sends
    // `userContext` at all). `browsingContext.contextCreated`
    // is EXCLUDED from the presence half: it already carried
    // `userContext` before this milestone (pre-existing
    // correct surface), so counting it would let the old
    // binary pass.
    const withUC = events.filter((e) => typeof e.params?.userContext === 'string'
      && e.method !== 'browsingContext.contextCreated');
    const cross = events.filter((e) => {
      const c = e.params?.context;
      const u = e.params?.userContext;
      if (typeof u !== 'string') return false;
      return (c === defCtx && u !== 'default') || (c === namedCtx && u !== uc);
    });
    const bothPresent = withUC.some((e) => e.params?.context === defCtx && e.params.userContext === 'default')
      && withUC.some((e) => e.params?.context === namedCtx && e.params.userContext === uc);
    check('12-discrimination', cross.length === 0 && bothPresent,
      cross.length ? `cross=${JSON.stringify(cross.slice(0, 3).map((e) => [e.method, e.params.context, e.params.userContext]))}` : `scanned ${events.length} events, ${withUC.length} carry userContext, bothPresent=${bothPresent}`);
  } finally {
    try { ws.close(); } catch { /* already closed */ }
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
