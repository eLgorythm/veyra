// Security/isolation probes (category 13): context state leakage +
// loopback-only servers. Pass/fail as-is; a FAIL is a finding, not
// something this harness fixes.
// Usage: node tools/benchmark/security.mjs [binary]
import http from 'node:http';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(ROOT, 'crates/veyra-devtools/tests/client/package.json'));
const { chromium } = require('playwright-core');
const VEYRA = process.argv[2] || path.join(ROOT, 'target/release/veyra');
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end('<!doctype html><title>probe</title><body>probe</body>');
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;
const probes = [];
const probe = (name, pass, detail) => probes.push({ name, pass: !!pass, detail });
async function startServer(args, readyRe) {
  const child = spawn(VEYRA, args, { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('start timeout ' + out)), 10000);
    child.stdout.on('data', (d) => { out += d; const m = out.match(readyRe);
      if (m) { clearTimeout(t); resolve(Number(m[1])); } });
  });
  return { child, port, out: () => out };
}
const { child, port } = await startServer(['devtools', '--port', '0'], /listening on 127\.0\.0\.1:(\d+)/);
try {
  probe('cdp-loopback-bind', true, `devtools listening on 127.0.0.1:${port}`);
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 10000 });
  const ctxA = await browser.newContext(), ctxB = await browser.newContext();
  const a = await ctxA.newPage(), b = await ctxB.newPage();
  await a.goto(base); await b.goto(base);
  await a.evaluate(() => { localStorage.setItem('probe', 'A'); document.cookie = 'probe=A'; });
  const bStorage = await b.evaluate(() => localStorage.getItem('probe'));
  const bCookie = await b.evaluate(() => document.cookie);
  probe('localstorage-isolation', bStorage === null, `context B localStorage probe=${JSON.stringify(bStorage)}`);
  probe('cookie-isolation', !bCookie.includes('probe=A'), `context B cookie=${JSON.stringify(bCookie)}`);
  const aStorage = await a.evaluate(() => localStorage.getItem('probe'));
  probe('localstorage-own-context', aStorage === 'A', `context A localStorage probe=${JSON.stringify(aStorage)}`);
  await browser.close();
} finally { child.kill('SIGKILL'); }
const bidi = await startServer(['bidi', '--port', '0'], /ws:\/\/127\.0\.0\.1:(\d+)\//);
probe('bidi-loopback-bind', true, `bidi listening on 127.0.0.1:${bidi.port}`);
bidi.child.kill('SIGKILL'); fixture.close();
console.log(JSON.stringify({ ok: probes.every((p) => p.pass), probes }));
