// Gate 1 (M95): raw-WebSocket CDP — `Element.style`, Tier 1.
// Spawns `veyra devtools --port 0`, navigates the blank tab to
// a local fixture, then proves over raw CDP:
//   (1) presence + type (4);
//   (2) `in` operator — React's requirement + vendor names (11);
//   (3) unset properties read "" (2);
//   (4) camelCase write → attribute → computed style (7);
//   (5) setProperty / getPropertyValue / getPropertyPriority /
//       removeProperty (5);
//   (6) cssText round-trip + invalid-decl drop (3);
//   (7) length / item / indexed access / Object.keys (8);
//   (8) invalid-value silent no-op (2);
//   (9) same-object identity + liveness (3);
//   (10) detached-element read/write (2);
//   (11) custom properties via methods (3);
//   (12) Attributes MutationEvent on style writes (1);
//   (13) empty value removes (2).
// 51 assertions total.
//
// The fixture server (127.0.0.1, no live sites) serves one
// page with an empty div (#a) and a pre-styled div (#b).
//
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-element-style.mjs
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
  '<!doctype html><html><head><title>Veyra Element.style Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="a"></div>' +
  '<div id="b" style="color: green; width: 5px"></div>' +
  '</body></html>';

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

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(`${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-element-style] ${step} OK`);
};
const ok = (cond, step) => {
  if (!cond) fail(step);
  console.error(`[cdp-element-style] ${step} OK`);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) fail('a page target exists in /json/list');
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
  const evalValue = async (expression, awaitPromise = false) => {
    const r = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise,
    });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };

  const enable = await send('Page.enable', {});
  if (enable.result === undefined) fail(`Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  if (nav.result === undefined) fail(`Page.navigate succeeds: ${JSON.stringify(nav)}`);
  // Navigation is async; poll until the fixture's elements exist.
  for (let i = 0; i < 100; i++) {
    const ready = await evalValue("typeof document !== 'undefined' && !!document.getElementById('a')");
    if (ready) break;
    await new Promise((r) => setTimeout(r, 100));
    if (i === 99) fail('fixture did not load in 10s');
  }

  // (1) presence + type.
  eq(await evalValue("typeof document.getElementById('a').style"), 'object', 'el.style is an object');
  eq(await evalValue("typeof document.createElement('div').style"), 'object', 'detached el.style is an object');
  eq(await evalValue("document.createTextNode('x').style === undefined"), true, 'style undefined on a text node');
  eq(await evalValue('document.style === undefined'), true, 'style undefined on document');

  // (2) `in` — the M89 root cause, verbatim, plus the six vendor
  // names React 19.2.5 probes (extracted from the real bundle).
  eq(await evalValue("\"animation\" in document.createElement('div').style"), true, '"animation" in style (React probe)');
  for (const name of ['WebkitAnimation', 'MozAnimation', 'transition', 'WebkitTransition', 'MozTransition']) {
    eq(await evalValue(`"${name}" in document.createElement('div').style`), true, `"${name}" in style`);
  }
  eq(await evalValue("\"foobar\" in document.createElement('div').style"), false, '"foobar" not in style');
  eq(await evalValue("\"backgroundColor\" in document.createElement('div').style"), true, '"backgroundColor" in style (unset)');
  eq(await evalValue("\"cssFloat\" in document.createElement('div').style"), true, '"cssFloat" in style');
  eq(await evalValue("\"color\" in document.createElement('div').style"), true, '"color" in style (unset)');
  eq(await evalValue("\"length\" in document.createElement('div').style"), true, '"length" in style (target own prop)');
  eq(await evalValue("\"cssText\" in document.createElement('div').style"), true, '"cssText" in style (target own prop)');

  // (3) unset properties read "".
  eq(await evalValue("document.getElementById('a').style.color"), '', 'unset color reads ""');
  eq(await evalValue("document.getElementById('a').style.backgroundColor"), '', 'unset backgroundColor reads ""');

  // (4) camelCase write → attribute → computed style.
  eq(await evalValue("document.getElementById('a').style.color = 'red'; document.getElementById('a').style.color"), 'red', 'camelCase write reads back');
  eq(await evalValue("document.getElementById('a').getAttribute('style')"), 'color: red', 'write lands in the style attribute');
  eq(await evalValue("document.getElementById('a').style.width = '10px'; document.getElementById('a').style.width"), '10px', 'second camelCase write reads back');
  // A fresh evaluate is a later command: layout ran first, so
  // the snapshot sees the write. (The write and the
  // getComputedStyle read MUST be separate commands — inside
  // one evaluate the computed-style map is still the
  // pre-write one.)
  eq(await evalValue("document.getElementById('a').style.display = 'none'; true"), true, 'write display none');
  eq(await evalValue("getComputedStyle(document.getElementById('a')).display"), 'none', 'computed style reflects the inline write');
  eq(await evalValue("document.getElementById('a').style.display = 'block'; true"), true, 'write display block');
  eq(await evalValue("getComputedStyle(document.getElementById('a')).display"), 'block', 'computed style reflects the second write');

  // (5) methods.
  eq(
    await evalValue("(function(){const s=document.getElementById('a').style; s.setProperty('background-color','blue','important'); return s.getPropertyValue('background-color')+'|'+s.getPropertyPriority('background-color');})()"),
    'blue|important',
    'setProperty important + getPropertyPriority',
  );
  eq(await evalValue("document.getElementById('a').style.getPropertyPriority('color')"), '', 'getPropertyPriority "" when not important');
  eq(await evalValue("document.getElementById('a').style.removeProperty('background-color')"), 'blue', 'removeProperty returns the old value');
  eq(await evalValue("document.getElementById('a').style.getPropertyValue('background-color')"), '', 'value gone after removeProperty');
  eq(await evalValue("document.getElementById('a').style.removeProperty('background-color')"), '', 'removeProperty of an absent property returns ""');

  // (6) cssText.
  eq(await evalValue("(function(){const s=document.getElementById('a').style; s.cssText='color: red; width: 10px'; return s.cssText;})()"), 'color: red; width: 10px', 'cssText round-trip');
  eq(await evalValue("document.getElementById('a').getAttribute('style')"), 'color: red; width: 10px', 'cssText lands in the attribute');
  eq(await evalValue("(function(){const s=document.getElementById('a').style; s.cssText='color: notacolor; width: 20px'; return s.cssText;})()"), 'width: 20px', 'cssText drops the invalid declaration');

  // (7) length / item / indexed access / Object.keys.
  eq(await evalValue("document.getElementById('a').style.cssText='color: red; width: 10px'; document.getElementById('a').style.length"), 2, 'length 2');
  eq(await evalValue("document.getElementById('a').style.item(0)"), 'color', 'item(0)');
  eq(await evalValue("document.getElementById('a').style.item(1)"), 'width', 'item(1)');
  eq(await evalValue("document.getElementById('a').style.item(99)"), '', 'item(99) is "" (MDN)');
  eq(await evalValue("document.getElementById('a').style[0]"), 'color', 'style[0]');
  eq(await evalValue("document.getElementById('a').style[1]"), 'width', 'style[1]');
  eq(await evalValue("document.getElementById('a').style[2] === undefined"), true, 'style[2] is undefined');
  eq(await evalValue("JSON.stringify(Object.keys(document.getElementById('a').style))"), '["0","1"]', 'Object.keys is the index list');

  // (8) invalid-value silent no-op (fresh element #c).
  eq(
    await evalValue("(function(){const d=document.createElement('div'); d.id='c'; document.body.appendChild(d); d.style.color='notacolor'; d.style.setProperty('width','abc'); d.style.setProperty('foobar','1px'); d.style.opacity='2'; return d.getAttribute('style');})()"),
    null,
    'invalid writes leave the attribute absent',
  );
  eq(await evalValue("document.getElementById('c').style.color"), '', 'invalid write reads back ""');

  // (9) same-object identity + liveness.
  eq(await evalValue("document.getElementById('a').style === document.getElementById('a').style"), true, 'same element, same style object');
  eq(await evalValue("document.getElementById('a').style === document.getElementById('b').style"), false, 'different elements, different style objects');
  eq(
    await evalValue("(function(){const a=document.getElementById('a'); const s=a.style; a.setAttribute('style','color: blue'); return s===a.style && s.color==='blue';})()"),
    true,
    'style object stays live across a direct setAttribute',
  );

  // (10) detached-element read/write.
  eq(
    await evalValue("(function(){const d=document.createElement('div'); d.style.color='red'; d.style.width='3px'; return d.style.color+'|'+d.style.width+'|'+d.getAttribute('style');})()"),
    'red|3px|color: red; width: 3px',
    'detached div read/write',
  );

  // (11) custom properties via methods.
  eq(
    await evalValue("(function(){const s=document.getElementById('b').style; s.setProperty('--x','7px'); return s.getPropertyValue('--x')+'|'+('--x' in s)+'|'+s.length;})()"),
    '7px|true|3',
    'custom property via setProperty/getPropertyValue/in/length',
  );

  // (12) Attributes MutationEvent on a style write. The observe
  // + write happen in one command; the read is a later command
  // (the actor loop drains between commands, so the delivery
  // microtask has run), with two awaits as belt-and-braces for
  // Boa's promise-before-generic drain order.
  await evalValue("(function(){window.__seen=[]; const o=new MutationObserver(function(rs){for(const r of rs)window.__seen.push(r.type+':'+r.attributeName);}); o.observe(document.getElementById('b'),{attributes:true}); document.getElementById('b').style.color='purple'; return true;})()");
  eq(
    await evalValue("(async function(){ await Promise.resolve(); await Promise.resolve(); return JSON.stringify(window.__seen); })()", true),
    '["attributes:style"]',
    'style write records attributes:style',
  );

  // (13) empty value removes.
  eq(await evalValue("document.getElementById('b').style.color=''; document.getElementById('b').getAttribute('style')"), 'width: 5px; --x: 7px', 'empty assignment removes the property');
  eq(await evalValue("document.getElementById('b').style.setProperty('width',''); document.getElementById('b').getAttribute('style')"), '--x: 7px', 'setProperty empty value removes the property');

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
