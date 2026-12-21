// Gate 1 (M85): Puppeteer over BiDi — Canvas 2d Tier 1
// (`HTMLCanvasElement` + `CanvasRenderingContext2D`).
// The same assertions as Gate 1 (cdp-canvas.mjs), driven over
// BiDi.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture server (127.0.0.1, no live sites) serves one
// page; 127.0.0.1 is a loopback host, so it is a secure
// context. Canvas has no secure-context gating, so
// there is no non-secure group.
//
// Assertions (plan §2, 25 total): (1) 8, (2) 8, (3) 4,
// (4) 2, (5) 2, (6) 1.
//
// Usage: node puppeteer-canvas-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Canvas Fixture</title></head>' +
  '<body style="margin:0"><canvas id="c" width="300" height="150"></canvas></body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // Puppeteer's goto waits for `document.readyState ===
    // "complete"` (M80).
    await page.goto(fixtureUrl, { timeout: 30_000 });

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-canvas-bidi] ${step} OK`);
};

    // Poll helper: async results (digest promises) land in
    // page globals from a job-drained evaluate; poll until
    // the probe function returns non-null.
    const waitFor = async (step, fn, timeout = 30_000) => {
      const start = Date.now();
      for (;;) {
        const v = await page.evaluate(fn);
        if (v !== null && v !== undefined) return v;
        if (Date.now() - start > timeout) fail(step, 'timed out waiting for result');
        await new Promise((r) => setTimeout(r, 50));
      }
    };

// (1) presence / shape.
const presence = await page.evaluate(() => [
  typeof HTMLCanvasElement,
  document.createElement('canvas').constructor.name,
  typeof document.createElement('canvas').getContext,
  (() => {
    const c = document.createElement('canvas');
    const a = c.getContext('2d');
    return a !== null && a === c.getContext('2d');
  })(),
  document.createElement('canvas').getContext('webgl'),
  document.createElement('canvas').getContext('webgl2'),
  document.createElement('canvas').getContext('foo'),
  (() => {
    const c = document.createElement('canvas');
    return c.width + 'x' + c.height;
  })(),
]);
eq(presence[0], 'function', 'typeof HTMLCanvasElement');
eq(presence[1], 'HTMLCanvasElement', 'canvas constructor name');
eq(presence[2], 'function', 'typeof getContext');
eq(presence[3], true, 'getContext(2d) same object twice');
eq(presence[4], null, "getContext('webgl') is null");
eq(presence[5], null, "getContext('webgl2') is null");
eq(presence[6], null, "getContext('foo') is null");
eq(presence[7], '300x150', 'bare canvas defaults to 300x150');

// (2) drawing (fresh canvas, per-group isolation).
const draw = await page.evaluate(() => {
  const c = document.createElement('canvas');
  c.width = 100;
  c.height = 100;
  document.body.appendChild(c);
  const x = c.getContext('2d');
  x.fillStyle = '#ff0000';
  x.fillRect(10, 10, 20, 20);
  const red = [...x.getImageData(15, 15, 1, 1).data].join(',');
  const outside = [...x.getImageData(5, 5, 1, 1).data].join(',');
  x.clearRect(10, 10, 20, 20);
  const cleared = [...x.getImageData(15, 15, 1, 1).data].join(',');
  x.strokeStyle = 'blue';
  x.beginPath();
  x.moveTo(0, 0);
  x.lineTo(99, 99);
  x.stroke();
  const diag = [...x.getImageData(50, 50, 1, 1).data].join(',');
  x.fillStyle = 'not-a-color';
  const kept = x.fillStyle;
  x.save();
  x.translate(50, 0);
  x.fillStyle = 'blue';
  x.fillRect(0, 0, 10, 10);
  x.restore();
  const moved = [...x.getImageData(55, 5, 1, 1).data].join(',');
  const unmoved = [...x.getImageData(5, 90, 1, 1).data].join(',');
  const restored = x.fillStyle;
  return [red, outside, cleared, diag, kept, moved, unmoved, restored];
});
eq(draw[0], '255,0,0,255', 'fillRect red pixel');
eq(draw[1], '0,0,0,0', 'pixel outside the rect is transparent');
eq(draw[2], '0,0,0,0', 'clearRect erases');
eq(draw[3], '0,0,255,255', 'diagonal stroke centre pixel');
eq(draw[4], '#ff0000', 'invalid fillStyle ignored');
eq(draw[5], '0,0,255,255', 'save/translate lands at the translated pixel');
eq(draw[6], '0,0,0,0', 'translated rect does not paint the origin');
eq(draw[7], '#ff0000', 'restore brings back the fill colour');

// (3) reset on `width` set.
const reset = await page.evaluate(() => {
  const c = document.createElement('canvas');
  c.width = 100;
  c.height = 100;
  document.body.appendChild(c);
  const x = c.getContext('2d');
  x.fillStyle = 'red';
  x.fillRect(0, 0, 100, 100);
  const before = [...x.getImageData(50, 50, 1, 1).data].join(',');
  c.width = 200;
  const after = [...x.getImageData(50, 50, 1, 1).data].join(',');
  return [before, after, c.width, c.getContext('2d') === x];
});
eq(reset[0], '255,0,0,255', 'reset group: red before the resize');
eq(reset[1], '0,0,0,0', 'reset group: transparent after width set');
eq(reset[2], 200, 'reset group: width reads 200');
eq(reset[3], true, 'reset group: context object survives the reset');

// (4) toDataURL.
const url = await page.evaluate(() => {
  const c = document.createElement('canvas');
  c.width = 10;
  c.height = 10;
  document.body.appendChild(c);
  const x = c.getContext('2d');
  x.fillStyle = 'red';
  x.fillRect(0, 0, 10, 10);
  return c.toDataURL();
});
eq(
  url.startsWith('data:image/png;base64,iVBORw0KGgo'),
  true,
  'toDataURL PNG magic prefix',
);
eq(url.length > 100, true, 'toDataURL non-trivial length');

// (5) compositing: same page, screenshot before and after
// drawing on the fixture canvas — only the drawing
// differs.
const plain = await page.screenshot();
eq(
  plain[0] === 0x89 && plain[1] === 0x50 && plain[2] === 0x4e && plain[3] === 0x47,
  true,
  'screenshot is a PNG',
);
await page.evaluate(() => {
  const c = document.querySelector('#c');
  const x = c.getContext('2d');
  x.fillStyle = '#ff0000';
  x.fillRect(0, 0, 300, 150);
  const stripes = ['#00ff00', '#0000ff', '#ffff00', '#ff00ff', '#00ffff'];
  for (let i = 0; i < 5; i++) {
    x.fillStyle = stripes[i];
    x.fillRect(20 + i * 50, 20, 40, 110);
  }
  x.strokeStyle = 'blue';
  x.beginPath();
  x.moveTo(0, 0);
  x.lineTo(299, 149);
  x.stroke();
});
const drawn = await page.screenshot();
eq(
  drawn.length > plain.length,
  true,
  'drawn canvas screenshot is larger than undrawn',
);

// (6) M71 payoff: canvas 2d PRESENT.
eq(
  await page.evaluate(
    () => typeof document.createElement('canvas').getContext('2d'),
  ),
  'object',
  'M71 checklist: canvas 2d present',
);
    console.error('[puppeteer-canvas-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-canvas-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
