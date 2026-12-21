// Gate 2 (M38): raw-WebSocket CDP smoke for
// `Input.dispatchKeyEvent` / `Input.insertText` /
// `DOM.resolveNode` by objectId. Spawns `veyra devtools
// --port 0`, navigates the blank tab to a local fixture, then
// proves over raw CDP:
//   1. `Input.insertText` replaces the selection through
//      `beforeinput` + `input`.
//   2. `Input.dispatchKeyEvent` keyDown '!' (text '!') inserts
//      at the caret through keydown -> keypress -> beforeinput
//      -> input, and keyUp fires keyup.
//   3. Backspace deletes the char before the caret through
//      `beforeinput` / `input` (`deleteContentBackward`).
//   4. An unknown key event `type` errors with "unknown key
//      event type".
//   5. `Input.insertText` without `text` errors with "text
//      must be a string".
//   6. `DOM.resolveNode` with ONLY an `objectId` resolves the
//      node (the M37 §7 bug: the server arm used to discard
//      the objectId, so this errored with "no nodeId,
//      backendNodeId or objectId given").
//   7. `Input.dispatchTouchEvent` is armed since M40 (Gate 2
//      `cdp-touch.mjs` covers its behaviour).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-input-keyboard.mjs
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
  '<!doctype html><title>Veyra Keyboard Fixture</title>' +
  '<body style="margin:0">' +
  '<input id="name" value="Elfan">' +
  '<textarea id="bio">hello</textarea>' +
  '<script>' +
  'window.__events = [];' +
  "function log(e) { window.__events.push(e.type + ':' + (e.data === null || e.data === undefined ? '' : e.data) + ':' + (e.inputType || '')); }" +
  "const name = document.getElementById('name');" +
  "name.addEventListener('keydown', (e) => window.__events.push('keydown:' + e.key + ':' + e.keyCode));" +
  "name.addEventListener('keypress', (e) => window.__events.push('keypress:' + e.key + ':' + e.charCode));" +
  "name.addEventListener('beforeinput', log);" +
  "name.addEventListener('input', log);" +
  "name.addEventListener('keyup', (e) => window.__events.push('keyup:' + e.key + ':' + e.keyCode));" +
  '</script>' +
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
  const evalValue = async (expression, extra = {}) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, ...extra });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };
  const evalObjectId = async (expression) => {
    const r = await send('Runtime.evaluate', { expression });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    const objectId = r.result?.result?.objectId;
    assert(objectId, `evaluate ${expression} returns an objectId: ${JSON.stringify(r)}`);
    return objectId;
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // Focus #name and move the caret to 0 (evaluate, as the
  // driver does through `focusNode` + `setSelectionRange`).
  await evalValue("document.getElementById('name').focus()");
  await evalValue("document.getElementById('name').setSelectionRange(0, 0)");

  // 1. `Input.insertText` replaces the selection: select all,
  // then insert 'X' -> value 'X', beforeinput + input once.
  await evalValue("document.getElementById('name').select()");
  const inserted = await send('Input.insertText', { text: 'X' });
  assert(inserted.result !== undefined, `insertText succeeds: ${JSON.stringify(inserted)}`);
  assert((await evalValue("document.getElementById('name').value")) === 'X', 'value is X after insertText');
  assert(
    (await evalValue('window.__events.join("|")')) === 'beforeinput:X:insertText|input:X:insertText',
    `beforeinput + input fired once each, got ${await evalValue('window.__events.join("|")')}`,
  );

  // Reset for step 2: value 'Elfan', caret 0, fresh log.
  await evalValue("window.__events = []; document.getElementById('name').value = 'Elfan'; document.getElementById('name').setSelectionRange(0, 0);");

  // 2. keyDown '!' (Shift+1: modifiers 8, vk 49) inserts at
  // the caret, then keyUp fires keyup.
  const down = await send('Input.dispatchKeyEvent', {
    type: 'keyDown', key: '!', code: 'Digit1', text: '!', windowsVirtualKeyCode: 49, modifiers: 8,
  });
  assert(down.result !== undefined, `keyDown succeeds: ${JSON.stringify(down)}`);
  const up = await send('Input.dispatchKeyEvent', {
    type: 'keyUp', key: '!', code: 'Digit1', windowsVirtualKeyCode: 49, modifiers: 8,
  });
  assert(up.result !== undefined, `keyUp succeeds: ${JSON.stringify(up)}`);
  assert((await evalValue("document.getElementById('name').value")) === '!Elfan', 'value is !Elfan after typing !');
  assert(
    (await evalValue('window.__events.join("|")')) ===
      'keydown:!:49|keypress:!:33|beforeinput:!:insertText|input:!:insertText|keyup:!:49',
    `full key sequence fired, got ${await evalValue('window.__events.join("|")')}`,
  );

  // 3. Backspace at caret 3 deletes 'l' -> '!Efan'.
  // (Value is '!Elfan': !(0) E(1) l(2) f(3) a(4) n(5); caret
  // after the '!' insert is 1, so move it to 3 first.)
  await evalValue("window.__events = []; document.getElementById('name').setSelectionRange(3, 3);");
  const backspace = await send('Input.dispatchKeyEvent', {
    type: 'keyDown', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8,
  });
  assert(backspace.result !== undefined, `Backspace keyDown succeeds: ${JSON.stringify(backspace)}`);
  assert((await evalValue("document.getElementById('name').value")) === '!Efan', 'value is !Efan after Backspace at caret 3');
  assert(
    (await evalValue('window.__events.join("|")')) ===
      'keydown:Backspace:8|beforeinput::deleteContentBackward|input::deleteContentBackward',
    `Backspace sequence fired, got ${await evalValue('window.__events.join("|")')}`,
  );

  // 4. An unknown key event type is an honest error.
  const unknown = await send('Input.dispatchKeyEvent', { type: 'keyHold', key: 'a' });
  assert(
    unknown.error && unknown.error.message.startsWith('unknown key event type'),
    `unknown type errors, got ${JSON.stringify(unknown)}`,
  );

  // 5. `Input.insertText` without `text` is an honest error.
  const noText = await send('Input.insertText', {});
  assert(
    noText.error && noText.error.message === 'text must be a string',
    `missing text errors, got ${JSON.stringify(noText)}`,
  );

  // 6. `DOM.resolveNode` with ONLY an `objectId` resolves the
  // node — the M37 §7 bug, fixed in M38.
  const objectId = await evalObjectId("document.getElementById('name')");
  const resolved = await send('DOM.resolveNode', { objectId });
  assert(
    resolved.result?.object?.subtype === 'node',
    `resolveNode by objectId returns a node object: ${JSON.stringify(resolved)}`,
  );
  const resolvedId = resolved.result.object.objectId;
  const tagName = await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function() { return this.tagName; }',
    objectId: resolvedId,
    returnByValue: true,
  });
  assert(
    tagName.result?.result?.value === 'INPUT',
    `the resolved handle really is #name: ${JSON.stringify(tagName)}`,
  );

  // 7. `Input.dispatchTouchEvent` is armed since M40 (it used to
  // be unimplemented — the old METHOD_NOT_FOUND assertion here
  // was replaced when M40 landed; the touch behaviour itself is
  // covered by Gate 2 `cdp-touch.mjs`).
  const touch = await send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [] });
  assert(
    touch.result !== undefined,
    `dispatchTouchEvent succeeds since M40, got ${JSON.stringify(touch)}`,
  );

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
