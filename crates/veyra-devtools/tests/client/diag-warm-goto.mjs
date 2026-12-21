// M90 diagnostic ONLY (NOT a regression gate — diag-* prefix keeps it out
// of the glob): same-tab warm re-navigation timing + server RSS.
// Spawns the release devtools server, connects via Playwright, and:
//   Phase T (tight): same page, 10 rapid re-gotos of /heavy-sub.html,
//     per-goto DCL ms + mean/median. No idle window: the threshold
//     binds, the idle flush cannot fire.
//   Phase I (idle gaps): same, but 50 ms sleep between gotos — the
//     actor idle loop (10 ms tick) should flush the pending collect
//     between navigations, so every goto should be a defer.
//   Phase W (wiki peak): 6 rapid re-gotos of /wiki.html, server VmRSS
//     sampled after each goto (peak during the loop) + after 500 ms
//     settle (steady state after the idle flush).
// Env: VEYRA_COLLECT_EVERY=N is inherited by the spawned server
// (1 = pre-M90 behaviour, 2 = shipped default, 4 = amortized).
// Prints one JSON line. Kills the server on exit.
import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import { chromium } from 'playwright-core';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const VEYRA = process.argv[2] || path.resolve(__dirname, '../../../../target/release/veyra');
const RUNS = 10;
const SLEEP_MS = 50;

function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}
const mean = (xs) => xs.reduce((a, b) => a + b, 0) / xs.length;

function wikiMarkup(repeat) {
  let out = '<!DOCTYPE html><html><head><title>Wiki-scale</title><style>'
    + 'article{margin:8px} h2{font-size:20px} p{line-height:1.5} '
    + 'a{color:#00f} ul{margin:4px} li{padding:2px} b{font-weight:700} '
    + '</style></head><body>';
  for (let i = 0; i < repeat; i++) {
    out += `<article><h2>Heading ${i}</h2><p>Some <b>bold</b> and <a href="/x">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>`;
  }
  return out + '</body></html>';
}
const WIKI = wikiMarkup(1150);
const HEAVY_SUB = '<!DOCTYPE html><html><head><title>Heavy-sub</title>'
  + '<link rel="stylesheet" href="/style.css"><script src="/app.js"></script></head>'
  + '<body style="margin:0"><div id="t">inline</div>'
  + Array.from({ length: 20 }, (_, i) => `<img src="/img${i}.png">`).join('')
  + '</body></html>';
const PNG_1X1 = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

function serveFixture() {
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      const url = new URL(req.url, 'http://127.0.0.1');
      const p = url.pathname;
      let status = 200;
      let type = 'text/html';
      let body;
      if (p === '/wiki.html') body = WIKI;
      else if (p === '/heavy-sub.html') body = HEAVY_SUB;
      else if (p === '/bare.html') body = '<!DOCTYPE html><html><head><title>Bare</title></head><body><div id="t">x</div></body></html>';
      else if (p === '/style.css') { type = 'text/css'; body = 'div{font-size:16px} img{width:100px;height:100px}'; }
      else if (p === '/app.js') { type = 'text/javascript'; body = "document.getElementById('t').textContent='ext';"; }
      else if (/^\/img\d+\.png$/.test(p)) { type = 'image/png'; body = PNG_1X1; }
      else { status = 404; body = 'nope'; }
      res.writeHead(status, { 'content-type': type, 'cache-control': 'max-age=60' });
      res.end(body);
    });
    srv.listen(0, '127.0.0.1', () => resolve({ srv, port: srv.address().port }));
  });
}

function startServer() {
  return new Promise((resolve, reject) => {
    const child = spawn(VEYRA, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    const onData = (d) => {
      out += d.toString();
      const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) {
        const port = Number(m[1]);
        const tick = () => {
          http.get(`http://127.0.0.1:${port}/json/version`, (res) => {
            if (res.statusCode === 200) {
              child.stdout.off('data', onData);
              resolve({ child, port });
            } else setTimeout(tick, 2);
          }).on('error', () => setTimeout(tick, 2));
        };
        tick();
      }
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', (d) => {
      out += d.toString();
      if (process.env.VEYRA_PROFILE_SETUP_JS) process.stderr.write(`[server-stderr] ${d}`);
    });
    child.on('error', reject);
    setTimeout(() => reject(new Error(`server did not start in 10s; output: ${out}`)), 10000);
  });
}

const rss = (pid) => {
  const st = fs.readFileSync(`/proc/${pid}/status`, 'utf8');
  return {
    vmrss: Number(st.match(/VmRSS:\s+(\d+)/)[1]),
    vmhwm: Number(st.match(/VmHWM:\s+(\d+)/)[1]),
  };
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const { srv, port: fixturePort } = await serveFixture();
const { child, port } = await startServer();
const result = { ok: true, binary: VEYRA, collectEvery: process.env.VEYRA_COLLECT_EVERY || 'default(2)' };
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 10000 });
  try {
    const context = await browser.newContext();
    const page = await context.newPage();
    const base = `http://127.0.0.1:${fixturePort}`;
    // M90: timestamp Playwright's own lifecycle events per goto to
    // locate the tight-loop cost (engine vs event delivery vs goto
    // bookkeeping). Markers are reset per goto; offsets are ms since
    // the goto call.
    let marks = [];
    page.on('domcontentloaded', () => marks.push(['dcl-event', +(performance.now() - marks.t0).toFixed(2)]));
    page.on('load', () => marks.push(['load-event', +(performance.now() - marks.t0).toFixed(2)]));
    page.on('framenavigated', () => marks.push(['framenavigated', +(performance.now() - marks.t0).toFixed(2)]));
    const timedGoto = async (url) => {
      marks = [];
      marks.t0 = performance.now();
      await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60000 });
      const gotoMs = +(performance.now() - marks.t0).toFixed(2);
      const m = Object.fromEntries(marks);
      return { gotoMs, ...m };
    };
    // Warm up: first goto (cold tab, no old runtime).
    await page.goto(`${base}/heavy-sub.html`, { waitUntil: 'domcontentloaded', timeout: 60000 });
    // Phase T: tight loop, same page.
    const tight = [];
    const tightMarks = [];
    for (let i = 0; i < RUNS; i++) {
      const r = await timedGoto(`${base}/heavy-sub.html`);
      tight.push(r.gotoMs);
      tightMarks.push(r);
    }
    result.tightHeavySub = { mean: +mean(tight).toFixed(2), median: +median(tight).toFixed(2), all: tight, marks: tightMarks };
    // Phase I: idle gaps (50 ms sleep between gotos).
    const idle = [];
    const idleMarks = [];
    for (let i = 0; i < RUNS; i++) {
      await sleep(SLEEP_MS);
      const r = await timedGoto(`${base}/heavy-sub.html`);
      idle.push(r.gotoMs);
      idleMarks.push(r);
    }
    result.idleHeavySub = { mean: +mean(idle).toFixed(2), median: +median(idle).toFixed(2), all: idle, marks: idleMarks };
    // Phase B (bare page, no subresources): if the tight-loop cost is
    // Playwright-client event backlog from subresource network events,
    // a bare page should stay fast even in a tight loop.
    const BARE = '<!DOCTYPE html><html><head><title>Bare</title></head><body><div id="t">x</div></body></html>';
    const bare = [];
    for (let i = 0; i < RUNS; i++) {
      const t0 = performance.now();
      await page.goto(`${base}/bare.html`, { waitUntil: 'domcontentloaded', timeout: 60000 });
      bare.push(+(performance.now() - t0).toFixed(2));
    }
    result.tightBare = { mean: +mean(bare).toFixed(2), median: +median(bare).toFixed(2), all: bare };
    // Phase W: wiki peak RSS, rapid re-gotos, same page.
    await page.goto(`${base}/wiki.html`, { waitUntil: 'domcontentloaded', timeout: 60000 });
    await sleep(500);
    const settledBefore = rss(child.pid);
    const wikiRss = [];
    const wikiDcl = [];
    for (let i = 0; i < 6; i++) {
      const t0 = performance.now();
      await page.goto(`${base}/wiki.html`, { waitUntil: 'domcontentloaded', timeout: 60000 });
      wikiDcl.push(+(performance.now() - t0).toFixed(2));
      wikiRss.push(rss(child.pid).vmrss);
    }
    await sleep(500);
    const settledAfter = rss(child.pid);
    result.wikiTight = {
      dclMean: +mean(wikiDcl).toFixed(2), dclMedian: +median(wikiDcl).toFixed(2), dclAll: wikiDcl,
      rssBeforeKiB: settledBefore.vmrss, rssDuringKiB: wikiRss,
      rssPeakKiB: Math.max(...wikiRss), rssAfterSettleKiB: settledAfter.vmrss,
      hwmKiB: settledAfter.vmhwm,
    };
    await context.close();
  } finally {
    await browser.close();
  }
} finally {
  child.kill('SIGKILL');
  srv.close();
}
console.log(JSON.stringify(result));
