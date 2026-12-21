// Gate 2 (M34): raw-WebSocket CDP smoke for fresh objectIds from
// `DOM.resolveNode`. Reproduces the exact sequence Playwright's
// `boundingBox()` makes: resolveNode #target twice (two DIFFERENT
// ids), release the first, then `DOM.getBoxModel` via the second
// must still work — before M34 both resolves returned the same
// (stable) id, so releasing the first killed the second and
// `boundingBox()` returned null.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-objectid-fresh.mjs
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

// Same geometry as the Rust DOM fixture: #target 200x100 content,
// padding 10, border 5, margin 20, at (20,20) border box.
const fixtureHtml =
  '<!doctype html><title>Veyra ObjectId Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target" style="width:200px;height:100px;padding:10px;border:5px solid red;margin:20px">Target text</div>' +
  '<ul><li>one</li><li>two</li><li>three</li></ul>' +
  '<div id="hidden" style="display:none">Hidden</div>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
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

const assert = (cond, message) => {
  if (!cond) fail(message);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  assert(page, 'a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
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
    // Events are ignored here.
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // #target's backendNodeId via DOM.getDocument.
  const doc = await send('DOM.getDocument', { depth: -1 });
  const findInTree = (node, wantId) => {
    if (node.attributes) {
      for (let i = 0; i < node.attributes.length; i += 2) {
        if (node.attributes[i] === 'id' && node.attributes[i + 1] === wantId) return node;
      }
    }
    for (const child of node.children ?? []) {
      const found = findInTree(child, wantId);
      if (found) return found;
    }
    return null;
  };
  const target = findInTree(doc.result.root, 'target');
  assert(target, '#target is in the document tree');
  const backend = target.backendNodeId;
  assert(typeof backend === 'number', `#target has a backendNodeId: ${JSON.stringify(target)}`);

  const resolveNode = async () => {
    const r = await send('DOM.resolveNode', { backendNodeId: backend });
    const objectId = r.result?.object?.objectId;
    assert(typeof objectId === 'string', `resolveNode returns an objectId: ${JSON.stringify(r)}`);
    return objectId;
  };

  // 1. Two resolves mint two DIFFERENT ids.
  const idA = await resolveNode();
  const idB = await resolveNode();
  assert(idA !== idB, `two resolves mint different ids: ${idA} vs ${idB}`);

  // 2. Both ids resolve the box (border width 230, content width 200).
  const boxOf = async (objectId) => {
    const r = await send('DOM.getBoxModel', { objectId });
    assert(r.result?.model !== undefined, `getBoxModel via ${objectId} succeeds: ${JSON.stringify(r)}`);
    return r.result.model;
  };
  const modelA = await boxOf(idA);
  assert(modelA.width === 230, `box via first id is 230 wide: ${JSON.stringify(modelA)}`);
  assert(
    modelA.content[2] - modelA.content[0] === 200,
    `content quad via first id is 200 wide: ${JSON.stringify(modelA.content)}`,
  );
  const modelB = await boxOf(idB);
  assert(modelB.width === 230, `box via second id is 230 wide: ${JSON.stringify(modelB)}`);

  // 3. Release the first id; the second must still work.
  const relA = await send('Runtime.releaseObject', { objectId: idA });
  assert(relA.result !== undefined, `releaseObject of the first id succeeds: ${JSON.stringify(relA)}`);
  const modelBAfter = await boxOf(idB);
  assert(modelBAfter.width === 230, `box via second id still OK after releasing the first: ${JSON.stringify(modelBAfter)}`);

  // 4. The released id is now stale.
  const goneA = await send('DOM.getBoxModel', { objectId: idA });
  assert(goneA.error !== undefined, `getBoxModel via released id is an error: ${JSON.stringify(goneA)}`);
  assert(
    goneA.error.message === 'Could not find object with given id',
    `released id reports the stale-id error: ${JSON.stringify(goneA.error)}`,
  );

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
