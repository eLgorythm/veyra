// Gate (testgaps T-13, BiDi): DOM paint pixels — the screenshot
// PNG actually contains the painted colors.
// The BiDi twin of playwright-paint-pixels.mjs; same assertions,
// driven over WebDriver BiDi (screenshot via
// `page.screenshot({encoding: 'binary'})`). See that file for the
// evidence and the in-script PNG decoder.
//
// Usage: node puppeteer-paint-pixels-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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
const fixtureUrl = `http://127.0.0.1:${port}/`;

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

let code = 0;
let passed = 0;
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
    await page.goto(fixtureUrl, { timeout: 30_000 });

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-paint-pixels-bidi] ${step} OK`);
      passed += 1;
    };

    const blue = await page.evaluate(() => {
      const b = document.getElementById('blue').getBoundingClientRect();
      return {
        cx: Math.round(b.left + b.width / 2),
        cy: Math.round(b.top + b.height / 2),
      };
    });

    // The screenshot covers the viewport; read its live size
    // (same fix as the CDP twin — never hardcode 800x600).
    const viewport = await page.evaluate(() => `${window.innerWidth}x${window.innerHeight}`);
    const shot = await page.screenshot({ encoding: 'binary' });
    const png = decodePng(Buffer.from(shot));
    eq(`${png.width}x${png.height}`, viewport, '1 PNG matches the viewport size');
    eq(png.pixel(10, 10).join(','), '255,0,0,255', '2 pixel (10,10) is red');
    eq(
      png.pixel(blue.cx, blue.cy).join(','),
      '0,0,255,255',
      `3 pixel at #blue center (${blue.cx},${blue.cy}) is blue`,
    );

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-paint-pixels-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-paint-pixels-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
