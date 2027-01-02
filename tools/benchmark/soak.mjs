// Soak stability + memory per context (categories 11/12).
// Usage: node tools/benchmark/soak.mjs [binary] [seconds] [contexts]
// Repeated navigations across N browser contexts over CDP; samples
// server RSS; reports crashes, RSS start/peak/end, cost per context.
import http from 'node:http';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(ROOT, 'crates/veyra-devtools/tests/client/package.json'));
const { chromium } = require('playwright-core');
const VEYRA = process.argv[2] || path.join(ROOT, 'target/release/veyra');
const SECONDS = Number(process.argv[3] || 600), CONTEXTS = Number(process.argv[4] || 8);
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(`<!doctype html><title>soak</title><body><h1>${req.url}</h1><script>let s=0;for(let i=0;i<10000;i++)s+=i;document.title='soak '+s</script></body>`);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${fixture.address().port}`;
const server = spawn(VEYRA, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '';
const cdpPort = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('start timeout ' + out)), 10000);
  server.stdout.on('data', (d) => { out += d; const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(t); resolve(Number(m[1])); } });
});
const rss = () => { try { return Number(fs.readFileSync(`/proc/${server.pid}/status`, 'utf8')
  .match(/VmRSS:\s+(\d+) kB/)[1]) / 1024; } catch { return null; } };
let crashes = 0, navigations = 0; const samples = [];
server.on('exit', () => { crashes++; });
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10000 });
  const rssBefore = rss();
  const mode = process.env.VEYRA_SOAK_MODE || 'normal';
  const pages = [];
  for (let i = 0; i < CONTEXTS; i++) {
    const ctx = await browser.newContext(); pages.push(await ctx.newPage());
  }
  if (mode !== 'normal') {
    const bcdp = await browser.newBrowserCDPSession();
    for (const id of (await bcdp.send('Target.getBrowserContexts')).browserContextIds)
      await bcdp.send('Veyra.setRenderingMode', { browserContextId: id, mode });
  }
  const rssContexts = rss();
  const deadline = Date.now() + SECONDS * 1000; let round = 0;
  while (Date.now() < deadline) {
    for (const page of pages) {
      await page.goto(`${base}/r${round}`, { timeout: 15000 }); navigations++;
    }
    round++; samples.push({ t: Math.round((SECONDS * 1000 - (deadline - Date.now())) / 1000), rss_mb: rss() });
  }
  const rssEnd = rss();
  await browser.close();
  console.log(JSON.stringify({ ok: true, mode, binary: VEYRA, seconds: SECONDS, contexts: CONTEXTS, rounds: round,
    navigations, crashes, rss_before_mb: rssBefore, rss_contexts_mb: rssContexts,
    rss_end_mb: rssEnd, rss_peak_mb: Math.max(...samples.map((s) => s.rss_mb || 0)),
    per_context_mb: rssContexts && rssBefore ? +((rssContexts - rssBefore) / CONTEXTS).toFixed(2) : null,
    samples }));
} finally { server.kill('SIGKILL'); fixture.close(); }
