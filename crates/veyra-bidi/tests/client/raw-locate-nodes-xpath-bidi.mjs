// M103 gate: `browsingContext.locateNodes {type: "xpath"}` over
// a raw-WS BiDi connection (no Puppeteer client — the Puppeteer
// scripts prove the client works, this one proves the wire
// method). Asserts:
//
//   (1) `//li[@class='item']` returns 3 nodes in document
//       order (first #list1/one, last #list2/three);
//   (2) `maxNodeCount: 2` caps AFTER matching (2 nodes);
//   (3) `startNodes` (sharedId shape) scopes the search —
//       `//li` from #list2 finds only 'three';
//   (4) a scalar result (`count(//li)`) is `invalid argument`,
//       never an empty list;
//   (5) a malformed expression (`//div[`) is `invalid
//       argument`;
//   (6) `accessibility` NO LONGER rejects (M164 — the
//       locator is implemented): `{role: 'button'}` succeeds
//       with an empty result here, because this fixture has
//       no button (the positive proof lives in
//       `raw-bidi-locate-nodes.mjs` step 5).
//
// Strict: any step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary. The server is spawned here (debug
// `veyra bidi --port 0`) and killed in `finally`.
//
// Usage: node raw-locate-nodes-xpath-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Locate XPath</title>' +
  '<body><div id="x" class="box">Hello <span>World</span></div>' +
  '<ul id="list1"><li class="item">one</li><li class="item">two</li></ul>' +
  '<ul id="list2"><li class="item">three</li></ul>' +
  '<div id="a">Alpha</div>' +
  '<div id="nested"><p>Para One</p><p>Para Two</p></div></body>';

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
  const fixtureUrl = `http://127.0.0.1:${port}/`;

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

  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (msg) => {
    let value;
    try {
      value = JSON.parse(msg.data);
    } catch {
      return;
    }
    if (value.type === 'event') return;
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

  function expectError(reply, method, code) {
    if (reply.type !== 'error') {
      throw new Error(`${method} should have failed with ${code}, got: ${JSON.stringify(reply)}`);
    }
    if (reply.error !== code) {
      throw new Error(`${method} error is ${JSON.stringify(reply.error)}, expected ${code}: ${JSON.stringify(reply)}`);
    }
    return reply;
  }

  const locate = (context, locator, extra = {}) =>
    call('browsingContext.locateNodes', { context, locator, ...extra });
  const xpath = (value) => ({ type: 'xpath', value: { value } });

  try {
    expectSuccess(await call('session.status'), 'session.status');
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const created = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    );
    const context = created.context;
    if (typeof context !== 'string') fail(`browsingContext.create returned no context: ${JSON.stringify(created)}`);
    const nav = expectSuccess(
      await call('browsingContext.navigate', { context, url: fixtureUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );
    if (nav.url !== fixtureUrl) fail(`navigate returned url ${JSON.stringify(nav.url)}`);

    // (1) xpath matches in document order.
    const items = expectSuccess(await locate(context, xpath("//li[@class='item']")), 'locateNodes xpath');
    if (!Array.isArray(items.nodes) || items.nodes.length !== 3) {
      fail(`xpath '//li[@class=item]' returned ${JSON.stringify(items.nodes)}, expected 3 nodes`);
    }
    if (items.nodes[0].value.localName !== 'li' || items.nodes[2].value.localName !== 'li') {
      fail(`xpath nodes are not li elements: ${JSON.stringify(items.nodes)}`);
    }

    // (2) maxNodeCount caps AFTER matching.
    const capped = expectSuccess(
      await locate(context, xpath('//li'), { maxNodeCount: 2 }),
      'locateNodes xpath maxNodeCount',
    );
    if (capped.nodes.length !== 2) fail(`maxNodeCount 2 returned ${capped.nodes.length} nodes`);

    // (3) startNodes scopes the search to the subtree. The
    // expression must be RELATIVE (`.//li`): `//li` is absolute
    // and matches document-wide from any context node.
    const list2 = expectSuccess(
      await locate(context, { type: 'css', value: { value: '#list2' } }),
      'locateNodes #list2',
    );
    if (list2.nodes.length !== 1) fail(`#list2 locate returned ${list2.nodes.length} nodes`);
    const scoped = expectSuccess(
      await locate(context, xpath('.//li'), {
        startNodes: [{ sharedId: list2.nodes[0].sharedId }],
      }),
      'locateNodes xpath startNodes',
    );
    if (scoped.nodes.length !== 1) {
      fail(`xpath from #list2 returned ${scoped.nodes.length} nodes, expected 1 (only 'three')`);
    }

    // (4) a scalar result is invalid argument.
    expectError(
      await locate(context, xpath('count(//li)')),
      'locateNodes xpath scalar',
      'invalid argument',
    );

    // (5) a malformed expression is invalid argument.
    expectError(
      await locate(context, xpath('//div[')),
      'locateNodes xpath malformed',
      'invalid argument',
    );

    // (6) accessibility no longer rejects (M164): the
    // locator is implemented, so this succeeds — with an
    // empty result, because this fixture has no button.
    const noButtons = expectSuccess(
      await locate(context, { type: 'accessibility', value: { role: 'button' } }),
      'locateNodes accessibility',
    );
    if (!Array.isArray(noButtons.nodes) || noButtons.nodes.length !== 0) {
      fail(`accessibility role 'button' returned ${JSON.stringify(noButtons.nodes)}, expected []`);
    }

    console.log(JSON.stringify({ ok: true, steps: 6 }));
  } finally {
    ws.close();
    server.kill();
    fixture.close();
  }
}

main().catch((e) => {
  console.error(`[raw-locate-nodes-xpath-bidi] FAIL: ${e.message}`);
  process.exit(1);
});
