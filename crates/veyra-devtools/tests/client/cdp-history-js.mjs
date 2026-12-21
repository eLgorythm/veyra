// Gate 2 (M57): raw-WebSocket CDP — the JS history API.
// Same surface as Gate 1 (playwright-history-js.mjs), but
// through raw CDP `Runtime.evaluate` + `Page.getNavigationHistory`:
// `history.state` / `back()` / `forward()` / `go()` /
// `pushState` / `replaceState` / `scrollRestoration` /
// `popstate` (`addEventListener` + `window.onpopstate`), and the
// pushState entry visible in `Page.getNavigationHistory`.
//
// The CDP tab starts with ONE about:blank entry (M52 note), so
// goto A/B/C is length 4. Raw CDP evaluates run against the
// engine's current runtime directly — no Playwright pending-
// document machinery — so no navigation wait is needed after a
// JS-triggered traversal: the evaluate reply already comes
// after the traversal landed (the deferred drain runs inside
// the evaluate).
//
// `ws` lives in the bidi client's node_modules (see
// cdp-history.mjs). Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-history-js.mjs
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
  '../../../../target/release/veyra',
  import.meta.url,
).pathname;

const pageHtml = (marker) =>
  `<html><head><title>Page ${marker}</title></head><body>` +
  `<div id="m">${marker}</div>` +
  `<script>document.getElementById('m').textContent = '${marker}-js';` +
  `window.__pop = [];` +
  `window.addEventListener('popstate', function(e) {` +
  `  window.__pop.push(JSON.stringify(e.state));` +
  `  var log = localStorage.getItem('pop-log') || '';` +
  `  localStorage.setItem('pop-log', log + JSON.stringify(e.state) + ';');` +
  `});</script>` +
  `</body></html>`;

const fixture = http.createServer((req, res) => {
  const marker = (req.url || '/').slice(1, 2).toUpperCase();
  if (!['A', 'B', 'C'].includes(marker)) {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('<html><body>not found</body></html>');
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml(marker));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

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

  const evalValue = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
    });
    assert(
      reply.result !== undefined && reply.result.exceptionDetails === undefined,
      `evaluate ${JSON.stringify(expression)} succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result.result.value;
  };

  const history = async () => {
    const reply = await send('Page.getNavigationHistory', {});
    assert(
      reply.result !== undefined,
      `Page.getNavigationHistory succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result;
  };

  const eq = (got, expected, step) => {
    assert(
      JSON.stringify(got) === JSON.stringify(expected),
      `${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`,
    );
    console.error(`[cdp-history-js] ${step} OK`);
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);

  // 1. Navigate A, B, C; history.length is 4 (blank + A + B + C).
  for (const marker of ['a', 'b', 'c']) {
    const nav = await send('Page.navigate', { url: `${origin}/${marker}` });
    assert(nav.result !== undefined, `Page.navigate /${marker} succeeds: ${JSON.stringify(nav)}`);
  }
  eq(await evalValue('document.title'), 'Page C', '1 title C');
  eq(await evalValue('history.length'), 4, '1 history.length after A/B/C');
  eq(await evalValue('history.state'), null, '1 state is null');
  eq(await evalValue('typeof history.back'), 'function', '1 typeof back');
  eq(await evalValue('typeof history.forward'), 'function', '1 typeof forward');
  eq(await evalValue('typeof history.go'), 'function', '1 typeof go');
  eq(await evalValue('typeof history.pushState'), 'function', '1 typeof pushState');
  eq(await evalValue('typeof history.replaceState'), 'function', '1 typeof replaceState');
  eq(await evalValue('history.scrollRestoration'), 'auto', '1 scrollRestoration auto');

  // 2. pushState: new entry, state round-trips, URL changes —
  // and the pushed entry is visible in getNavigationHistory.
  await evalValue(`history.pushState({ p: 'C1', n: 1 }, '', '/c1')`);
  eq(await evalValue('history.length'), 5, '2 length after pushState');
  eq(await evalValue('history.state.p'), 'C1', '2 state.p after pushState');
  eq(await evalValue('history.state.n'), 1, '2 state.n after pushState');
  eq(await evalValue(`location.href.endsWith('/c1')`), true, '2 href ends /c1');
  const hPush = await history();
  eq(hPush.currentIndex, 4, '2 currentIndex after pushState');
  eq(hPush.entries.length, 5, '2 5 entries after pushState');
  eq(hPush.entries[4].url, `${origin}/c1`, '2 pushed entry url in history');
  eq(hPush.entries[4].title, 'Page C', '2 pushed entry title in history');

  // 3. replaceState: same position, replaced state + URL.
  await evalValue(`history.replaceState({ p: 'C2' }, '', '/c2')`);
  eq(await evalValue('history.length'), 5, '3 length after replaceState');
  eq(await evalValue('history.state.p'), 'C2', '3 state.p after replaceState');
  eq(await evalValue(`location.href.endsWith('/c2')`), true, '3 href ends /c2');
  const hRepl = await history();
  eq(hRepl.currentIndex, 4, '3 currentIndex after replaceState');
  eq(hRepl.entries[4].url, `${origin}/c2`, '3 replaced entry url in history');

  // 4. back() via JS: lands on C, state null, popstate fired
  // with the null state.
  await evalValue(`localStorage.removeItem('pop-log')`);
  await evalValue(`history.back()`);
  eq(await evalValue('document.title'), 'Page C', '4 title C after back');
  eq(await evalValue('history.state'), null, '4 state null after back');
  eq(await evalValue('JSON.stringify(window.__pop)'), '["null"]', '4 popstate logged null');
  eq(await evalValue(`localStorage.getItem('pop-log')`), 'null;', '4 pop-log null');

  // 5. go(-3) walks to the first blank, go(3) returns to C.
  await evalValue(`history.go(-3)`);
  eq(await evalValue('document.title'), '', '5 title blank after go(-3)');
  await evalValue(`history.go(3)`);
  eq(await evalValue('document.title'), 'Page C', '5 title C after go(3)');
  eq(await evalValue('history.state'), null, '5 state null after go(3)');
  eq(await evalValue('JSON.stringify(window.__pop)'), '["null","null"]', '5 popstate logged null x2 (bfcache realm)');

  // 6. go(0) reloads the current entry (no push, no popstate),
  // and the forward entry survives: forward() lands on C2
  // with its state and its popstate.
  await evalValue(`localStorage.removeItem('pop-log')`);
  await evalValue(`history.go(0)`);
  eq(await evalValue('document.title'), 'Page C', '6 title C after go(0)');
  eq(await evalValue('history.length'), 5, '6 length unchanged by go(0)');
  eq(await evalValue(`localStorage.getItem('pop-log')`), null, '6 no popstate on reload');
  await evalValue(`history.forward()`);
  eq(await evalValue('document.title'), 'Page C', '6 title C after forward');
  eq(await evalValue('history.state.p'), 'C2', '6 state.p C2 after forward');
  eq(await evalValue(`localStorage.getItem('pop-log')`), '{"p":"C2"};', '6 popstate logged C2');

  // 7. No-ops at the end: forward() and go(99) change nothing
  // and fire no popstate.
  await evalValue(`history.forward()`);
  eq(await evalValue('document.title'), 'Page C', '7 title unchanged by no-op forward');
  eq(await evalValue(`localStorage.getItem('pop-log')`), '{"p":"C2"};', '7 no popstate on no-op forward');
  await evalValue(`history.go(99)`);
  eq(await evalValue('document.title'), 'Page C', '7 title unchanged by go(99)');
  eq(await evalValue(`localStorage.getItem('pop-log')`), '{"p":"C2"};', '7 no popstate on go(99)');

  // 8. Two back() calls in ONE evaluate traverse twice, in
  // order: B -> C2 (state C2) then C2 -> C (state null).
  await send('Page.navigate', { url: `${origin}/b` });
  eq(await evalValue('history.length'), 6, '8 length after goto B');
  await evalValue(`localStorage.removeItem('pop-log')`);
  await evalValue(`history.back(); history.back();`);
  eq(await evalValue('document.title'), 'Page C', '8 title C after two back()');
  eq(await evalValue('history.state'), null, '8 state null after two back()');
  eq(await evalValue(`localStorage.getItem('pop-log')`), '{"p":"C2"};null;', '8 pop-log order C2 then null');
  eq(await evalValue('JSON.stringify(window.__pop)'), '["null"]', '8 final document saw only its own popstate');

  // 9. Cross-origin pushState throws a SecurityError TypeError.
  const thrown = await evalValue(`(() => {
    try {
      history.pushState({}, '', 'http://example.com/x');
      return 'no-throw';
    } catch (e) {
      return e.name + ':' + e.message;
    }
  })()`);
  assert(thrown.includes('SecurityError'), `9 cross-origin pushState throws, got ${JSON.stringify(thrown)}`);
  console.error('[cdp-history-js] 9 cross-origin pushState throws OK');

  // 10. State survives a real navigation + a CDP goBack: pushState
  // on B, goto C, Page.goBack lands on the pushed entry with its
  // state — and the CDP traversal fires popstate too (M57: the
  // shared traversal path dispatches it, not just the JS drain).
  await send('Page.navigate', { url: `${origin}/b` });
  await evalValue(`history.pushState({ p: 'B1' }, '', '/b1')`);
  await send('Page.navigate', { url: `${origin}/c` });
  eq(await evalValue('document.title'), 'Page C', '10 title C');
  await evalValue(`localStorage.removeItem('pop-log')`);
  const backToB1 = await send('Page.goBack', {});
  assert(backToB1.result !== undefined, `10 Page.goBack succeeds: ${JSON.stringify(backToB1)}`);
  eq(await evalValue('document.title'), 'Page B', '10 title B after CDP goBack');
  eq(await evalValue('history.state.p'), 'B1', '10 state.p B1 after CDP goBack');
  eq(await evalValue(`location.href.endsWith('/b1')`), true, '10 href ends /b1');
  eq(await evalValue(`localStorage.getItem('pop-log')`), '{"p":"B1"};', '10 popstate fired by CDP goBack');

  // 11. window.onpopstate: assignment fires (after the
  // addEventListener handler), assigning null clears it.
  await evalValue(`window.onpopstate = (e) => {
    window.__pop.push('on:' + JSON.stringify(e.state));
  }; 'assigned'`);
  eq(await evalValue('window.onpopstate !== null'), true, '11 onpopstate assigned');
  await evalValue(`window.dispatchEvent(new Event('popstate'))`);
  eq(await evalValue('window.__pop.length'), 3, '11 both handlers fired');
  eq(await evalValue('window.__pop[2]'), 'on:undefined', '11 onpopstate fired second');
  await evalValue(`window.onpopstate = null; 'cleared'`);
  eq(await evalValue('window.onpopstate'), null, '11 onpopstate cleared');
  await evalValue(`window.dispatchEvent(new Event('popstate'))`);
  eq(await evalValue('window.__pop.length'), 4, '11 only addEventListener fired');

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  console.log(JSON.stringify({ ok: true, steps: 11 }));
} catch (e) {
  fail(`unexpected error: ${e && e.stack ? e.stack : e}`);
}
