// M139 item-4 AUDIT probe part 3 (CDP): what does
// Runtime.exceptionThrown carry for (a) a page <script> with a
// syntax error, (b) a static <script type=module> throwing
// new Error, (c) a static module throwing a primitive?
// Runs against the UNMODIFIED tree. Prints raw observations.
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

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const pageParseHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body><div id="t">ok</div>' +
  '<script>\n\nconst x = ;\n</script>' +
  '</body></html>';
const pageModErrHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body><div id="t">ok</div>' +
  '<script type="module">\nthrow new Error(\'mod-err-boom\');\n</script>' +
  '</body></html>';
const pageModPrimHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body><div id="t">ok</div>' +
  '<script type="module">\nthrow \'mod-prim-boom\';\n</script>' +
  '</body></html>';
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page-parse') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageParseHtml);
  } else if (url.pathname === '/page-mod-err') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageModErrHtml);
  } else if (url.pathname === '/page-mod-prim') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageModPrimHtml);
  } else {
    res.writeHead(404);
    res.end();
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) throw new Error('no page target in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  const exceptionEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'Runtime.exceptionThrown') exceptionEvents.push(value.params);
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });

  await send('Runtime.enable', {});
  await send('Page.enable', {});

  const navEvents = async (path) => {
    const before = exceptionEvents.length;
    await send('Page.navigate', { url: `${fixtureUrl}${path}` });
    await sleep(600);
    return exceptionEvents.slice(before);
  };

  console.log('A page-parse exceptionThrown:', JSON.stringify(await navEvents('page-parse'), null, 2));
  console.log('B page-mod-err exceptionThrown:', JSON.stringify(await navEvents('page-mod-err'), null, 2));
  console.log('C page-mod-prim exceptionThrown:', JSON.stringify(await navEvents('page-mod-prim'), null, 2));

  server.kill('SIGTERM');
  fixture.close();
  ws.close();
  process.exit(0);
} catch (e) {
  console.error(`PROBE ERROR: ${e.stack ?? e}\nserver stdout: ${serverOut}\nstderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
}
