// Gate 2 (M27): raw-WebSocket CDP smoke for the DOM domain.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a
// local fixture, then exercises DOM.getDocument,
// DOM.describeNode, DOM.resolveNode, DOM.getContentQuads and
// DOM.getBoxModel over the page WebSocket — the same calls a
// real automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-dom.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).
//
// Fixture geometry (hand-computed; body margin 0, content-box):
// #target is the first child of body: width 200, height 100,
// padding 10, border 5, margin 20 — so the content box is
// (35,35,200,100) and the border box is (20,20,230,130). The
// margin quad's top edge is y=20, not y=0: Veyra's layout
// transfers a first child's collapsed top margin to the parent
// (see docs/DOM_EVALUATION.md §4).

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

const fixtureHtml =
  '<!doctype html><title>Veyra DOM Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target" style="width:200px;height:100px;padding:10px;border:5px solid #000;margin:20px;background:#FF4136">Target text</div>' +
  '<ul><li>one</li><li>two</li><li>three</li></ul>' +
  '<div id="hidden" style="display:none">Hidden text</div>' +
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

const approx = (a, b) => Math.abs(a - b) < 0.01;
const quadEq = (q, expected) =>
  Array.isArray(q) &&
  q.length === 8 &&
  q.every((v, i) => approx(v, expected[i]));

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

  // 1. DOM.getDocument, depth -1: root nodeType 9, #target in the tree.
  const doc = await send('DOM.getDocument', { depth: -1 });
  assert(doc.result !== undefined, `getDocument returns a result: ${JSON.stringify(doc)}`);
  const root = doc.result.root;
  assert(root.nodeType === 9, `root is the document node: ${JSON.stringify(root)}`);
  const findNode = (node, name, idAttr) => {
    if (
      node.nodeName === name &&
      (idAttr === undefined ||
        (Array.isArray(node.attributes) &&
          node.attributes.some((v, i) => node.attributes[i - 1] === 'id' && v === idAttr)))
    ) {
      return node;
    }
    for (const child of node.children ?? []) {
      const found = findNode(child, name, idAttr);
      if (found) return found;
    }
    return null;
  };
  const targetNode = findNode(root, 'DIV', 'target');
  assert(targetNode, '#target is in the document tree');
  assert(
    targetNode.backendNodeId !== undefined,
    `#target has a backendNodeId: ${JSON.stringify(targetNode)}`,
  );

  // 2. Runtime.evaluate -> objectId -> DOM.describeNode -> same backendNodeId.
  const evalReply = await send('Runtime.evaluate', {
    expression: "document.getElementById('target')",
  });
  const objectId = evalReply.result?.result?.objectId;
  assert(objectId, `evaluate returns an objectId: ${JSON.stringify(evalReply)}`);
  assert(
    evalReply.result.result.subtype === 'node',
    `node result carries subtype node: ${JSON.stringify(evalReply.result.result)}`,
  );
  const desc = await send('DOM.describeNode', { objectId });
  assert(desc.result !== undefined, `describeNode returns a result: ${JSON.stringify(desc)}`);
  assert(
    desc.result.node.backendNodeId === targetNode.backendNodeId,
    `describeNode backendNodeId matches getDocument: ${JSON.stringify(desc.result.node)}`,
  );
  assert(typeof desc.result.node.frameId === 'string', 'M214 owner frameId present');

  // 3. DOM.resolveNode -> objectId back -> callFunctionOn reads tagName.
  const resolved = await send('DOM.resolveNode', {
    backendNodeId: targetNode.backendNodeId,
  });
  assert(resolved.result !== undefined, `resolveNode returns a result: ${JSON.stringify(resolved)}`);
  const resolvedId = resolved.result.object.objectId;
  assert(resolvedId, 'resolveNode returns an objectId');
  assert(
    resolved.result.object.subtype === 'node',
    'resolved object has subtype node',
  );
  const call = await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function() { return this.tagName; }',
    objectId: resolvedId,
  });
  assert(
    call.result?.result?.value === 'DIV',
    `callFunctionOn on the resolved node returns DIV: ${JSON.stringify(call)}`,
  );

  // 4. DOM.getContentQuads: the content box (35,35,200,100).
  const quads = await send('DOM.getContentQuads', {
    backendNodeId: targetNode.backendNodeId,
  });
  assert(quads.result !== undefined, `getContentQuads returns a result: ${JSON.stringify(quads)}`);
  assert(
    quads.result.quads.length === 1,
    `one quad for a block element: ${JSON.stringify(quads.result.quads)}`,
  );
  assert(
    quadEq(quads.result.quads[0], [35, 35, 235, 35, 235, 135, 35, 135]),
    `content quad is (35,35,200,100): ${JSON.stringify(quads.result.quads[0])}`,
  );

  // 5. DOM.getBoxModel: width/height 230/130 + all four quads.
  const box = await send('DOM.getBoxModel', {
    backendNodeId: targetNode.backendNodeId,
  });
  assert(box.result !== undefined, `getBoxModel returns a result: ${JSON.stringify(box)}`);
  const model = box.result.model;
  assert(model.width === 230 && model.height === 130, `border box is 230x130: ${JSON.stringify(model)}`);
  assert(
    quadEq(model.content, [35, 35, 235, 35, 235, 135, 35, 135]),
    `content quad matches: ${JSON.stringify(model.content)}`,
  );
  assert(
    quadEq(model.border, [20, 20, 250, 20, 250, 150, 20, 150]),
    `border quad matches: ${JSON.stringify(model.border)}`,
  );

  // 6. #hidden -> "Node does not have a layout object".
  const hiddenNode = findNode(root, 'DIV', 'hidden');
  assert(hiddenNode, '#hidden is in the document tree');
  const hiddenQuads = await send('DOM.getContentQuads', {
    backendNodeId: hiddenNode.backendNodeId,
  });
  assert(
    hiddenQuads.error?.message === 'Node does not have a layout object',
    `#hidden errors exactly: ${JSON.stringify(hiddenQuads)}`,
  );

  ws.close();
  console.log(
    JSON.stringify({
      ok: true,
      targetBackendNodeId: targetNode.backendNodeId,
      contentQuad: quads.result.quads[0],
      boxWidth: model.width,
      boxHeight: model.height,
    }),
  );
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
