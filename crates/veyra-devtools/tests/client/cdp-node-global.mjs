// Gate 2 (M29): raw-WebSocket CDP smoke for the global `Node`
// constructor + traversal accessors. Spawns `veyra devtools
// --port 0`, navigates the blank tab to a local fixture, then
// checks the constants, `instanceof Node`, `nodeValue` /
// `firstChild` / `ownerDocument` / `attributes`, and that
// `new Node()` throws — the same calls a real automation client
// makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-node-global.mjs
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

const fixtureHtml =
  '<!doctype html><title>Veyra Node Global Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><div id="target" data-kind="main">Target text</div><div id="sibling">sib</div></div>' +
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

  // Evaluate `expression` and return its JSON-stringified value.
  const evaluate = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression: `JSON.stringify((() => { ${expression} })())`,
      returnByValue: true,
    });
    assert(
      reply.result?.result?.value !== undefined,
      `evaluate succeeds: ${JSON.stringify(reply)}`,
    );
    return JSON.parse(reply.result.result.value);
  };

  // 1. The 12 numeric constants + typeof/name.
  const constants = await evaluate(`
    return [Node.ELEMENT_NODE, Node.ATTRIBUTE_NODE, Node.TEXT_NODE,
      Node.CDATA_SECTION_NODE, Node.ENTITY_REFERENCE_NODE, Node.ENTITY_NODE,
      Node.PROCESSING_INSTRUCTION_NODE, Node.COMMENT_NODE, Node.DOCUMENT_NODE,
      Node.DOCUMENT_TYPE_NODE, Node.DOCUMENT_FRAGMENT_NODE, Node.NOTATION_NODE,
      typeof Node, Node.name];
  `);
  assert(
    JSON.stringify(constants) ===
      JSON.stringify([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 'function', 'Node']),
    `12 constants + typeof/name: ${JSON.stringify(constants)}`,
  );

  // 2. instanceof Node for document, body, element, text, comment.
  const instanceofChecks = await evaluate(`
    return {
      document: document instanceof Node,
      body: document.body instanceof Node,
      element: document.getElementById('target') instanceof Node,
      text: document.createTextNode('x') instanceof Node,
      comment: document.createComment('c') instanceof Node,
      plainObject: ({} instanceof Node),
      protoIsNodeProto: Object.getPrototypeOf(document.createTextNode('x')) === Text.prototype,
    };
  `);
  assert(instanceofChecks.document === true, `document instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.body === true, `body instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.element === true, `element instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.text === true, `text instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.comment === true, `comment instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.plainObject === false, `plain object is not instanceof Node: ${JSON.stringify(instanceofChecks)}`);
  assert(instanceofChecks.protoIsNodeProto === true, `text node proto is Text.prototype (M242): ${JSON.stringify(instanceofChecks)}`);

  // 3. Traversal accessors on the live fixture.
  const traversal = await evaluate(`
    const target = document.getElementById('target');
    return {
      firstText: target.firstChild.nodeValue,
      elementValue: target.nodeValue,
      ownerDoc: target.ownerDocument === document,
      docOwnerNull: document.ownerDocument === null,
      firstIsText: target.firstChild instanceof Node,
      nextIsSibling: target.nextSibling === document.getElementById('sibling'),
      prevNull: target.previousSibling === null,
      attrLength: target.attributes.length,
      attrName: target.attributes[1].name,
      attrValue: target.attributes[1].value,
    };
  `);
  assert(traversal.firstText === 'Target text', `firstChild.nodeValue: ${JSON.stringify(traversal)}`);
  assert(traversal.elementValue === null, `element nodeValue is null: ${JSON.stringify(traversal)}`);
  assert(traversal.ownerDoc === true, `ownerDocument === document: ${JSON.stringify(traversal)}`);
  assert(traversal.docOwnerNull === true, `document.ownerDocument is null: ${JSON.stringify(traversal)}`);
  assert(traversal.firstIsText === true, `firstChild instanceof Node: ${JSON.stringify(traversal)}`);
  assert(traversal.nextIsSibling === true, `nextSibling is #sibling: ${JSON.stringify(traversal)}`);
  assert(traversal.prevNull === true, `previousSibling is null: ${JSON.stringify(traversal)}`);
  assert(traversal.attrLength === 2, `attributes.length is 2 (id + data-kind): ${JSON.stringify(traversal)}`);
  assert(traversal.attrName === 'data-kind', `attributes[1].name: ${JSON.stringify(traversal)}`);
  assert(traversal.attrValue === 'main', `attributes[1].value: ${JSON.stringify(traversal)}`);

  // 4. `new Node()` and `Node()` both throw "Illegal constructor".
  const throws = await evaluate(`
    const out = {};
    try { new Node(); out.constructed = false; } catch (e) { out.constructed = String(e.message || e); }
    try { Node(); out.called = false; } catch (e) { out.called = String(e.message || e); }
    return out;
  `);
  assert(
    throws.constructed === 'Illegal constructor',
    `new Node() throws Illegal constructor: ${JSON.stringify(throws)}`,
  );
  assert(
    throws.called === 'Illegal constructor',
    `Node() throws Illegal constructor: ${JSON.stringify(throws)}`,
  );

  ws.close();
  console.log(
    JSON.stringify({
      ok: true,
      constants,
      instanceofChecks,
      traversal,
      throws,
    }),
  );
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
