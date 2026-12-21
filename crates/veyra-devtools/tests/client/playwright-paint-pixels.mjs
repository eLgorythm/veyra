// Gate (testgaps T-13, CDP): DOM paint pixels — the screenshot
// PNG actually contains the painted colors.
// Screenshots are asserted only by dimensions elsewhere
// (`cdp-screenshot-clip.mjs`); no gate decoded pixels before.
// The engine encodes RGBA8, color type 6, bit depth 8
// (`veyra-paint/src/raster.rs:107-109`, `png::Encoder`). The PNG
// is decoded in this script with Node `zlib` only (IHDR + IDAT
// inflate + unfilter, filters 0-4; color types 6 and 2).
//
// Assertions: PNG dimensions match the LIVE viewport size
// (read via evaluate — the screenshot covers the viewport,
// and Playwright sets it to its 1280x720 default on the CDP
// path, while the BiDi twin sees Puppeteer's 800x600 default;
// never hardcode 800x600); pixel (10,10) is red (255,0,0,255);
// the pixel at the CENTER of the actual #blue rect (read via
// evaluate before the screenshot — never assume an absolute
// position) is blue (0,0,255,255).
//
// Usage: node playwright-paint-pixels.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import zlib from 'node:zlib';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Paint Pixels Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div style="width:800px;height:600px;background:#FF0000;position:relative">' +
  '<div id="blue" style="width:100px;height:100px;background:#0000FF;position:absolute;left:200px;top:150px"></div>' +
  '</div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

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
const cdpPort = await new Promise((resolve, reject) => {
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
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

/// Minimal PNG decoder: 8-bit, color types 6 (RGBA) and 2 (RGB).
const decodePng = (buf) => {
  if (!buf.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))) {
    throw new Error('not a PNG');
  }
  let pos = 8;
  let width;
  let height;
  let bitDepth;
  let colorType;
  const idat = [];
  while (pos < buf.length) {
    const len = buf.readUInt32BE(pos);
    const type = buf.toString('ascii', pos + 4, pos + 8);
    const data = buf.subarray(pos + 8, pos + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
    } else if (type === 'IDAT') {
      idat.push(data);
    } else if (type === 'IEND') {
      break;
    }
    pos += 12 + len;
  }
  const bpp = colorType === 6 ? 4 : colorType === 2 ? 3 : null;
  if (bpp === null) throw new Error(`unsupported PNG color type ${colorType}`);
  if (bitDepth !== 8) throw new Error(`unsupported PNG bit depth ${bitDepth}`);
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const stride = width * bpp;
  const out = Buffer.alloc(width * height * bpp);
  let src = 0;
  for (let y = 0; y < height; y++) {
    const filter = raw[src++];
    const row = raw.subarray(src, src + stride);
    src += stride;
    const prev = y > 0 ? out.subarray((y - 1) * stride, y * stride) : null;
    const cur = out.subarray(y * stride, (y + 1) * stride);
    for (let x = 0; x < stride; x++) {
      const a = x >= bpp ? cur[x - bpp] : 0;
      const b = prev ? prev[x] : 0;
      const c = prev && x >= bpp ? prev[x - bpp] : 0;
      let v = row[x];
      if (filter === 1) v = (v + a) & 0xff;
      else if (filter === 2) v = (v + b) & 0xff;
      else if (filter === 3) v = (v + ((a + b) >> 1)) & 0xff;
      else if (filter === 4) {
        const p = a + b - c;
        const pa = Math.abs(p - a);
        const pb = Math.abs(p - b);
        const pc = Math.abs(p - c);
        v = (v + (pa <= pb && pa <= pc ? a : pb <= pc ? b : c)) & 0xff;
      } else if (filter !== 0) {
        throw new Error(`unknown PNG filter ${filter}`);
      }
      cur[x] = v;
    }
  }
  const pixel = (x, y) => {
    const o = (y * width + x) * bpp;
    return bpp === 4
      ? [out[o], out[o + 1], out[o + 2], out[o + 3]]
      : [out[o], out[o + 1], out[o + 2], 255];
  };
  return { width, height, colorType, pixel };
};

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-paint-pixels] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // Read the ACTUAL #blue rect first; sample its center.
    const blue = await page.evaluate(() => {
      const b = document.getElementById('blue').getBoundingClientRect();
      return {
        cx: Math.round(b.left + b.width / 2),
        cy: Math.round(b.top + b.height / 2),
      };
    });

    // The screenshot covers the viewport; read its live size.
    const viewport = await page.evaluate(() => `${window.innerWidth}x${window.innerHeight}`);
    const shot = await page.screenshot();
    const png = decodePng(shot);
    eq(`${png.width}x${png.height}`, viewport, '1 PNG matches the viewport size');
    eq(png.pixel(10, 10).join(','), '255,0,0,255', '2 pixel (10,10) is red');
    eq(
      png.pixel(blue.cx, blue.cy).join(','),
      '0,0,255,255',
      `3 pixel at #blue center (${blue.cx},${blue.cy}) is blue`,
    );
    passed = 3;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-paint-pixels] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
