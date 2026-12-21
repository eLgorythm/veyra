// Gate: pin asimetri exception CDP vs BiDi (N3) + unknown-method.
// Twin of puppeteer-exception-asymmetry-bidi.mjs.
// Build 12 tes re-run 8 (El 2026-12-12), T8-10 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. Raw WebSocket CDP:
// exceptionDetails membawa pesan; unknown method -32601.
// Usage: node cdp-exception-asymmetry.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const WebSocket = require('ws');
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[exception-asymmetry] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
let code = 0;
try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { ws.on('open', resolve); ws.on('error', reject); });
  let id = 0;
  const pending = new Map();
  ws.on('message', (data) => {
    const v = JSON.parse(data.toString());
    if (v.id !== undefined && pending.has(v.id)) { pending.get(v.id)(v); pending.delete(v.id); }
  });
  const call = (method, params = {}) => new Promise((resolve, reject) => {
    const mid = ++id;
    pending.set(mid, resolve);
    ws.send(JSON.stringify({ id: mid, method, params }));
    setTimeout(() => reject(new Error('timeout ' + method)), 10_000);
  });
  const thrown = await call('Runtime.evaluate', { expression: "throw new Error('asym-msg')", returnByValue: true });
  const det = thrown.result?.exceptionDetails;
  record('1 CDP exceptionDetails ada + text Uncaught', !!det && det.text === 'Uncaught', JSON.stringify(thrown));
  record('2 CDP exception.description membawa pesan (beda BiDi N3)',
    typeof det?.exception?.description === 'string' && det.exception.description.includes('asym-msg'),
    JSON.stringify(det?.exception));
  const unknown = await call('Nope.method', {});
  record('3 CDP unknown domain -32601 Method not found',
    unknown.error?.code === -32601 && unknown.error?.message === 'Method not found', JSON.stringify(unknown));
  const unknown2 = await call('Runtime.nope', {});
  record('4 CDP unknown method di domain dikenal -32601',
    unknown2.error?.code === -32601, JSON.stringify(unknown2));
  ws.close();
} catch (e) {
  console.error(`[exception-asymmetry] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  await sleep(100);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
