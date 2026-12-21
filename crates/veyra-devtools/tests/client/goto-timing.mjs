// Goto-timing driver script for the Veyra DevTools CDP server (M72).
// Measures, each as the median of 7 runs, against ONE `veyra` binary
// (argv[2], default: ../../../../target/release/veyra); run it twice
// (release + debug) and compare — the script itself never compares:
//   - goto -> DCL: page.goto(url, { waitUntil: 'domcontentloaded' })
//   - goto -> load: same goto, then waitForLoadState('load') (cumulative)
//   - startup: spawn -> first successful GET /json/version
//   - evaluate: page.evaluate('1+1') round-trip (the driver floor)
// Fixtures are served by a tiny local HTTP server (no external
// network): wiki (~9.2k styled elements, same generator as the Rust
// bench), heavy-sub (1 sheet + 1 script + 20 images), heavy-js (one
// inline script, 500k-iteration loop + DOM write). Each goto sample
// uses a FRESH browser context (cold HTTP cache). Prints one JSON
// line. Kills the server on exit.
// `--live`: additionally one single goto to en.wikipedia.org (fresh
// context, same two timings), printed as a SECOND JSON line labeled
// live/unstable — a reference column only, never a gate number.
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const VEYRA = process.argv[2] || path.resolve(__dirname, '../../../../target/release/veyra');
const LIVE = process.argv.includes('--live');
const RUNS = 7;
// Transparent 1x1 PNG (same bytes for every /imgN.png URL).
const PNG_1X1 = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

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
const HEAVY_JS = '<!DOCTYPE html><html><head><title>Heavy-js</title></head>'
  + '<body style="margin:0"><div id="t">none</div><script>'
  + "let x=0; for (let i=0;i<500000;i++) { x += i % 7; } document.getElementById('t').textContent = 'n' + x;"
  + '</script></body></html>';

function serveFixture() {
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      const url = new URL(req.url, 'http://127.0.0.1');
      const p = url.pathname;
      let status = 200;
      let type = 'text/html';
      let body;
      let cache = 'no-store';
      if (p === '/wiki.html') body = WIKI;
      else if (p === '/heavy-sub.html') body = HEAVY_SUB;
      else if (p === '/heavy-js.html') body = HEAVY_JS;
      else if (p === '/style.css') { type = 'text/css'; cache = 'max-age=60'; body = 'div{font-size:16px} img{width:100px;height:100px}'; }
      else if (p === '/app.js') { type = 'text/javascript'; cache = 'max-age=60'; body = "document.getElementById('t').textContent='ext';"; }
      else if (/^\/img\d+\.png$/.test(p)) { type = 'image/png'; cache = 'max-age=60'; body = PNG_1X1; }
      else { status = 404; body = 'nope'; }
      res.writeHead(status, { 'content-type': type, 'cache-control': cache });
      res.end(body);
    });
    srv.listen(0, '127.0.0.1', () => resolve({ srv, port: srv.address().port }));
  });
}

function startServer() {
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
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
              clearTimeout(killer);
              resolve({ child, port, startupMs: performance.now() - t0 });
            } else {
              setTimeout(tick, 2);
            }
          }).on('error', () => setTimeout(tick, 2));
        };
        tick();
      }
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', (d) => { out += d.toString(); });
    child.on('error', reject);
    // M93: cleared on success above — a pending 10 s timer keeps
    // the node loop alive after the JSON is printed (one cause
    // of the M92 "script does not exit" symptom).
    const killer = setTimeout(() => reject(new Error(`server did not start in 10s; output: ${out}`)), 10000);
  });
}

async function gotoSample(browser, url) {
  // Fresh context per sample: cold HTTP cache (per-context).
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const t0 = performance.now();
    await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60000 });
    const dclMs = performance.now() - t0;
    await page.waitForLoadState('load', { timeout: 60000 });
    const loadMs = performance.now() - t0;
    return { dclMs, loadMs };
  } finally {
    await context.close();
  }
}

const { srv, port: fixturePort } = await serveFixture();
const startupMs = [];
const evaluateMs = [];
const fixtures = {};
try {
  for (let i = 0; i < RUNS; i++) {
    const { child, startupMs: s } = await startServer();
    startupMs.push(s);
    child.kill('SIGKILL');
  }
  const { child, port } = await startServer();
  try {
    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 10000 });
    try {
      // Evaluate round-trip floor, one page, 7 samples.
      const context = await browser.newContext();
      const page = await context.newPage();
      await page.goto(`http://127.0.0.1:${fixturePort}/wiki.html`, { timeout: 60000 });
      for (let j = 0; j < RUNS; j++) {
        const t0 = performance.now();
        const v = await page.evaluate('1+1');
        if (v !== 2) throw new Error(`evaluate returned ${v}`);
        evaluateMs.push(performance.now() - t0);
      }
      await context.close();
      for (const [name, path] of [['wiki', '/wiki.html'], ['heavy-sub', '/heavy-sub.html'], ['heavy-js', '/heavy-js.html']]) {
        const dcl = [];
        const load = [];
        for (let i = 0; i < RUNS; i++) {
          const s = await gotoSample(browser, `http://127.0.0.1:${fixturePort}${path}`);
          dcl.push(s.dclMs);
          load.push(s.loadMs);
        }
        fixtures[name] = {
          gotoDclMs: { median: +median(dcl).toFixed(2), all: dcl.map((x) => +x.toFixed(2)) },
          gotoLoadMs: { median: +median(load).toFixed(2), all: load.map((x) => +x.toFixed(2)) },
        };
      }
    } finally {
      await browser.close();
    }
  } finally {
    child.kill('SIGKILL');
  }
  console.log(JSON.stringify({
    ok: true,
    binary: VEYRA,
    runs: RUNS,
    fixtures,
    startupMs: { median: +median(startupMs).toFixed(2), all: startupMs.map((x) => +x.toFixed(2)) },
    evaluateMs: { median: +median(evaluateMs).toFixed(2), all: evaluateMs.map((x) => +x.toFixed(2)) },
  }));
  if (LIVE) {
    // One single live reference (not a median, not a gate number).
    const { child, port } = await startServer();
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 10000 });
      try {
        const context = await browser.newContext();
        try {
          const page = await context.newPage();
          const t0 = performance.now();
          await page.goto('https://en.wikipedia.org/wiki/Internet', { waitUntil: 'domcontentloaded', timeout: 60000 });
          const dclMs = performance.now() - t0;
          await page.waitForLoadState('load', { timeout: 60000 });
          const loadMs = performance.now() - t0;
          const title = await page.title();
          console.log(JSON.stringify({
            live: true, ok: true, binary: VEYRA,
            note: 'live reference, single run, unstable — not a gate number',
            url: 'https://en.wikipedia.org/wiki/Internet',
            gotoDclMs: +dclMs.toFixed(2), gotoLoadMs: +loadMs.toFixed(2), title,
          }));
        } finally {
          await context.close();
        }
      } finally {
        await browser.close();
      }
    } finally {
      child.kill('SIGKILL');
    }
  }
} finally {
  // M93: exit explicitly — the process otherwise lingers after
  // the JSON is printed (pending timers + keep-alive sockets on
  // the fixture server keep the loop alive; M92 run 2 had to be
  // killed). Close the fixture server, then exit; the 500 ms
  // fallback covers a close held open by a lingering socket.
  // On the failure path the exception propagates past the
  // process.exit(0) below, so failures still exit non-zero.
  await new Promise((resolve) => {
    srv.close(() => resolve());
    setTimeout(resolve, 500);
  });
}
process.exit(0);
