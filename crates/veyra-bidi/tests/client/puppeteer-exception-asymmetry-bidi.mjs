// Gate: pin asimetri exception BiDi vs CDP (N3) + unknown-method.
// Twin of cdp-exception-asymmetry.mjs.
// Build 12 tes re-run 8 (El 2026-12-12), T8-10 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. Raw WebSocket BiDi:
// PIN exceptionDetails tanpa message (text "Uncaught",
// exception {type:"error"}); unknown method error string
// "unknown method" tanpa kode numerik.
// Usage: node puppeteer-exception-asymmetry-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const WebSocket = require('ws');
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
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
  const ws = new WebSocket(bidiWs);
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
  await call('session.new', { capabilities: {} });
  const ctx = (await call('browsingContext.create', { type: 'tab' })).result.context;
  const thrown = await call('script.evaluate', { expression: "throw new Error('asym-msg')", target: { context: ctx }, awaitPromise: false });
  const det = thrown.result?.exceptionDetails;
  record('1 BiDi exceptionDetails ada + text Uncaught', thrown.result?.type === 'exception' && det?.text === 'Uncaught', JSON.stringify(thrown));
  record('2 PIN N3: BiDi exception tanpa message (beda CDP description)',
    det?.exception?.type === 'error' && !JSON.stringify(det).includes('asym-msg'), JSON.stringify(det));
  const unknown = await call('nope.method', {});
  record('3 BiDi unknown method error string tanpa kode numerik',
    unknown.type === 'error' && unknown.error === 'unknown method' && unknown.code === undefined, JSON.stringify(unknown));
  const unknown2 = await call('browsingContext.nope', {});
  record('4 BiDi unknown method di modul dikenal bentuk sama',
    unknown2.type === 'error' && unknown2.error === 'unknown method' && String(unknown2.message).includes('browsingContext.nope'), JSON.stringify(unknown2));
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
