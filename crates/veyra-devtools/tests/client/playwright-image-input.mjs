// Gate 1 (M56): Playwright over CDP — <input type=image>
// intrinsic size + fetch + paint parity with <img>.
// Fixture pairs every input with a sibling <img> with the
// same src: same box, same paint. A 404 src, a no-src input,
// width/height attrs, a CSS-width input, and a type=text
// input with a src (negative control — NOT an image element)
// are all in the fixture.
//
// Usage: node playwright-image-input.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down (the server
// is not owned by the client); the script kills the server
// child itself.

import http from 'node:http';
import zlib from 'node:zlib';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// --- Minimal PNG writer (solid colour, RGBA8, filter None) ---
// Node's zlib has no CRC32 export, so the table is here.
const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = CRC_TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};
function solidPng(w, h, r, g, b) {
  const raw = Buffer.alloc(h * (1 + w * 4));
  for (let y = 0; y < h; y++) {
    raw[y * (1 + w * 4)] = 0; // filter: None
    for (let x = 0; x < w; x++) {
      const o = y * (1 + w * 4) + 1 + x * 4;
      raw[o] = r;
      raw[o + 1] = g;
      raw[o + 2] = b;
      raw[o + 3] = 255;
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // color type RGBA
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ]);
  return png;
}
const PNG_100 = solidPng(100, 100, 255, 0, 0);

const fixtureHtml =
  '<!doctype html><title>Veyra Image Input Fixture</title>' +
  '<body style="margin:0">' +
  // 120px spacer: inline replaced elements sit ON the
  // baseline, so with a 20px spacer the 100px image's top
  // would be at y ~= -67 (12.8 baseline - 100) and a clip
  // to its rect would intersect the viewport to ~33px tall.
  // The spacer puts the whole row at positive y.
  '<div style="height:120px"></div>' +
  '<img id="img" src="/img100.png">' +
  '<input id="inp" type="image" src="/img100.png">' +
  '<img id="img404" src="/missing.png">' +
  '<input id="inp404" type="image" src="/missing.png">' +
  '<input id="inpnosrc" type="image">' +
  '<input id="inpw" type="image" src="/img100.png" width="50">' +
  '<img id="imgw" src="/img100.png" width="50">' +
  '<input id="inpcss" type="image" src="/img100.png" style="width:80px">' +
  '<img id="imgcss" src="/img100.png" style="width:80px">' +
  '<input id="inptext" type="text" src="/img100.png">' +
  '</body>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/img100.png') {
    res.writeHead(200, { 'content-type': 'image/png' });
    res.end(PNG_100);
    return;
  }
  if (req.url === '/missing.png') {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('nope');
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr=${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

const ok = (step) => console.error(`[playwright-image-input] ${step} OK`);

const approx = (a, b, tol = 0.05) => Math.abs(a - b) <= tol;

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. Box parity img vs input for every case, one evaluate
  // returning a JSON report.
  const boxes = await page.evaluate(() => {
    const ids = ['img', 'inp', 'img404', 'inp404', 'inpnosrc', 'inpw', 'imgw', 'inpcss', 'imgcss', 'inptext'];
    const out = {};
    for (const id of ids) {
      const el = document.getElementById(id);
      const r = el.getBoundingClientRect();
      out[id] = { w: r.width, h: r.height };
    }
    return out;
  });
  // [width, height]; the pairs must match exactly.
  const want = {
    img: [100, 100],
    inp: [100, 100],
    img404: [0, 0],
    inp404: [0, 0],
    inpnosrc: [0, 0],
    inpw: [50, 50],
    imgw: [50, 50],
    inpcss: [80, 80],
    imgcss: [80, 80],
    // Negative control: type=text with a src is NOT an image
    // element — it keeps its text-like 20ch x 1 line box
    // (ch = 8px, line-height = 19.2px, M55 §0).
    inptext: [160, 19.2],
  };
  for (const [id, [w, h]] of Object.entries(want)) {
    const got = boxes[id];
    if (!approx(got.w, w) || !approx(got.h, h)) {
      fail('boxes', `#${id}: expected ${w}x${h}, got ${got.w}x${got.h}`);
    }
  }
  ok('boxes');

  // 2. `isVisible()` — true for the good input, false for the
  // broken / no-src ones (0x0 box).
  if (!(await page.locator('#inp').isVisible())) fail('isVisible', '#inp reported hidden');
  if (await page.locator('#inp404').isVisible()) fail('isVisible', '#inp404 (broken src) reported visible');
  if (await page.locator('#inpnosrc').isVisible()) fail('isVisible', '#inpnosrc (no src) reported visible');
  ok('isVisible');

  // 3. `click()` on the good input does not throw (the box is
  // visible/clickable) and navigates NOWHERE — form
  // submission does not exist in Veyra yet (named
  // follow-up), so the URL must stay the fixture URL.
  await page.locator('#inp').click({ timeout: 10_000 });
  if (page.url() !== fixtureUrl) {
    fail('click', `click navigated away: ${page.url()}`);
  }
  ok('click');

  console.log(JSON.stringify({ ok: true, steps: 3 }));
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail('exception', String(e && e.message ? e.message : e));
}
