// Latency bench for the Veyra DevTools CDP server (M21 Fase 3).
// Measures, each as the median of 7 runs, against a RELEASE
// `veyra` binary (argv[2], default: ../../../../target/release/veyra):
//   - server startup: spawn -> first successful GET /json/version
//   - evaluate round-trip: page.evaluate('1+1') via playwright-core
//   - screenshot round-trip: raw `Page.captureScreenshot` over
//     Node's built-in WebSocket (no client library wrapper —
//     Playwright's own page.screenshot() needs MutationObserver,
//     which Veyra does not implement; the raw call is the same
//     round-trip the server performs for any client).
// Prints one JSON line. Kills the server on exit.
// The fixture is served by a tiny local HTTP server (no external network).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const VEYRA = process.argv[2] || path.resolve(__dirname, '../../../../target/release/veyra');
const RUNS = 7;
const FIXTURE = `<!doctype html><title>Veyra CDP Fixture</title><body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF"><div style="width:100px;height:100px;background:#FF4136"></div></div></body>`;

function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

function serveFixture() {
  return new Promise((resolve) => {
    const srv = http.createServer((_req, res) => {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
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
        // Poll /json/version until it answers: the "listening"
        // line is printed before the tokio runtime accepts, so
        // startup is measured to the first successful HTTP reply.
        const tick = () => {
          http.get(`http://127.0.0.1:${port}/json/version`, (res) => {
            if (res.statusCode === 200) {
              child.stdout.off('data', onData);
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
    setTimeout(() => reject(new Error(`server did not start in 10s; output: ${out}`)), 10000);
  });
}

function jsonList(port) {
  return new Promise((resolve, reject) => {
    http.get(`http://127.0.0.1:${port}/json/list`, (res) => {
      let body = '';
      res.on('data', (d) => { body += d; });
      res.on('end', () => resolve(JSON.parse(body)));
    }).on('error', reject);
  });
}

// One raw CDP round-trip: Page.captureScreenshot on the page
// target's WebSocket, returning the base64 data length.
async function rawScreenshot(port) {
  const list = await jsonList(port);
  const page = list.find((e) => e.type === 'page');
  if (!page) throw new Error('no page target in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = (e) => reject(new Error(`ws open failed: ${e.message}`));
  });
  try {
    let id = 0;
    const call = (method, params) => new Promise((resolve, reject) => {
      const myId = ++id;
      const onMsg = (ev) => {
        let msg;
        try { msg = JSON.parse(ev.data); } catch { return; }
        if (msg.id !== myId) return; // events / other replies: skip
        ws.removeEventListener('message', onMsg);
        if (msg.error) reject(new Error(`${method}: ${JSON.stringify(msg.error)}`));
        else resolve(msg.result);
      };
      ws.addEventListener('message', onMsg);
      ws.send(JSON.stringify({ id: myId, method, params }));
    });
    // Consume nothing: the opening executionContextCreated event
    // has no id, so `call` skips it.
    const result = await call('Page.captureScreenshot', { format: 'png' });
    if (typeof result.data !== 'string' || result.data.length < 1000) {
      throw new Error(`screenshot data too small: ${result.data?.length}`);
    }
    return result.data.length;
  } finally {
    ws.close();
  }
}

const { srv, port: fixturePort } = await serveFixture();
const startupMs = [];
const evaluateMs = [];
const screenshotMs = [];
try {
  for (let i = 0; i < RUNS; i++) {
    const { child, port, startupMs: s } = await startServer();
    startupMs.push(s);
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
        timeout: 10000,
      });
      const context = browser.contexts()[0] ?? (await browser.newContext());
      const page = await context.newPage();
      await page.goto(`http://127.0.0.1:${fixturePort}/`, { timeout: 10000 });
      for (let j = 0; j < RUNS; j++) {
        let t0 = performance.now();
        const v = await page.evaluate('1+1');
        if (v !== 2) throw new Error(`evaluate returned ${v}`);
        evaluateMs.push(performance.now() - t0);
        t0 = performance.now();
        await rawScreenshot(port);
        screenshotMs.push(performance.now() - t0);
      }
      await browser.close();
    } finally {
      child.kill('SIGKILL');
    }
  }
  console.log(JSON.stringify({
    ok: true,
    binary: VEYRA,
    runs: RUNS,
    startupMs: { median: median(startupMs), all: startupMs.map((x) => +x.toFixed(2)) },
    evaluateMs: { median: median(evaluateMs), all: evaluateMs.map((x) => +x.toFixed(2)) },
    screenshotMs: { median: median(screenshotMs), all: screenshotMs.map((x) => +x.toFixed(2)) },
  }));
} finally {
  srv.close();
}
