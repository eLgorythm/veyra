// Latency bench for the Veyra BiDi server (M22 Fase 3).
// Measures, each as the median of 7 runs (evaluate/screenshot:
// 7 runs x 7 iterations = 49 samples each), against a RELEASE
// `veyra` binary (argv[2], default: ../../../../target/release/veyra):
//   - server startup: spawn -> first successful WS `session.status` reply
//     (BiDi has no `/json/version` to poll — the WS reply is the
//     readiness signal, same as M21's first HTTP reply).
//   - evaluate round-trip: raw `script.evaluate('1+1')` over
//     Node's built-in WebSocket (no client library wrapper).
//   - screenshot round-trip: raw `browsingContext.captureScreenshot`
//     over the same socket.
// Prints one JSON line. Kills the server on exit.
// The fixture is served by a tiny local HTTP server (no external network).
import { spawn } from 'node:child_process';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const VEYRA = process.argv[2] || path.resolve(__dirname, '../../../../target/release/veyra');
const RUNS = 7;
const FIXTURE = `<!doctype html><title>Veyra BiDi Fixture</title><body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF"><div style="width:100px;height:100px;background:#FF4136"></div></body>`;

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
    const child = spawn(VEYRA, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    const onData = (d) => {
      out += d.toString();
      const m = out.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        child.stdout.off('data', onData);
        // Poll session.status until it answers: the URL line is
        // printed before the tokio runtime accepts, so startup
        // is measured to the first successful BiDi reply.
        const ws = new WebSocket(m[1]);
        const tick = () => {
          ws.send(JSON.stringify({ id: 1, method: 'session.status', params: {} }));
        };
        ws.onopen = tick;
        ws.onmessage = (ev) => {
          let msg;
          try {
            msg = JSON.parse(ev.data);
          } catch {
            return;
          }
          if (msg.id === 1 && msg.type === 'success') {
            ws.close();
            resolve({ child, wsUrl: m[1], startupMs: performance.now() - t0 });
          }
        };
        ws.onerror = () => setTimeout(tick, 2);
      }
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', (d) => {
      out += d.toString();
    });
    child.on('error', reject);
    setTimeout(() => reject(new Error(`server did not start in 10s; output: ${out}`)), 10000);
  });
}

// Minimal raw BiDi client: one WS, id-matched calls, events skipped.
class RawBidi {
  constructor(wsUrl) {
    this.wsUrl = wsUrl;
    this.id = 0;
    this.pending = new Map();
  }
  async open() {
    this.ws = new WebSocket(this.wsUrl);
    await new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = () => reject(new Error('WebSocket connect failed'));
      setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10000);
    });
    this.ws.onmessage = (ev) => {
      let msg;
      try {
        msg = JSON.parse(ev.data);
      } catch {
        return;
      }
      if (msg.type === 'event') return; // events: skipped here
      const entry = this.pending.get(msg.id);
      if (entry) {
        this.pending.delete(msg.id);
        entry(msg);
      }
    };
  }
  call(method, params = {}) {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
      this.pending.set(id, (reply) => {
        clearTimeout(timeout);
        if (reply.type === 'error') {
          reject(new Error(`${method}: ${JSON.stringify(reply)}`));
        } else {
          resolve(reply.result);
        }
      });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  close() {
    try {
      this.ws.close();
    } catch {}
  }
}

const { srv, port: fixturePort } = await serveFixture();
const startupMs = [];
const evaluateMs = [];
const screenshotMs = [];
try {
  for (let i = 0; i < RUNS; i++) {
    const { child, wsUrl, startupMs: s } = await startServer();
    startupMs.push(s);
    try {
      const bidi = new RawBidi(wsUrl);
      await bidi.open();
      try {
        await bidi.call('session.new', { capabilities: {} });
        const { context } = await bidi.call('browsingContext.create', {
          type: 'tab',
          userContext: 'default',
        });
        await bidi.call('browsingContext.navigate', {
          context,
          url: `http://127.0.0.1:${fixturePort}/`,
          wait: 'complete',
        });
        for (let j = 0; j < RUNS; j++) {
          let t0 = performance.now();
          const v = await bidi.call('script.evaluate', {
            expression: '1+1',
            target: { context },
          });
          if (v.result?.value !== 2) throw new Error(`evaluate returned ${JSON.stringify(v)}`);
          evaluateMs.push(performance.now() - t0);
          t0 = performance.now();
          const shot = await bidi.call('browsingContext.captureScreenshot', {
            context,
            format: { type: 'image/png' },
          });
          if (typeof shot.data !== 'string' || shot.data.length < 1000) {
            throw new Error(`screenshot data too small: ${shot.data?.length}`);
          }
          screenshotMs.push(performance.now() - t0);
        }
        await bidi.call('browser.close');
      } finally {
        bidi.close();
      }
    } finally {
      child.kill('SIGKILL');
    }
  }
  console.log(
    JSON.stringify({
      ok: true,
      binary: VEYRA,
      runs: RUNS,
      startupMs: { median: median(startupMs), all: startupMs.map((x) => +x.toFixed(2)) },
      evaluateMs: { median: median(evaluateMs), all: evaluateMs.map((x) => +x.toFixed(2)) },
      screenshotMs: { median: median(screenshotMs), all: screenshotMs.map((x) => +x.toFixed(2)) },
    }),
  );
} finally {
  srv.close();
}
