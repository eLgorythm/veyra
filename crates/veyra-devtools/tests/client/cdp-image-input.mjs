// Gate 2 (M56): raw-WebSocket CDP smoke for <input
// type=image> — same box-parity surface as Gate 1 via
// `Runtime.evaluate` (returnByValue), PLUS a screenshot
// pixel check proving the image PAINTS at the input's box:
// the clipped screenshot of the input's rect is decoded
// (minimal PNG decoder — RGBA8, all five filters, using
// Node's built-in zlib) and every sampled pixel must be the
// image's red, not the white page background. A size-only
// gate is not enough for this milestone.
//
// Spawns `veyra devtools --port 0`, navigates the blank tab
// to a local fixture. `ws` is NOT in this directory's
// node_modules (only playwright-core is) — it lives in the
// bidi client's node_modules, so it is loaded via
// createRequire with a path relative to this file. Run from
// anywhere:
//   node crates/veyra-devtools/tests/client/cdp-image-input.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message
// on stderr).

import http from 'node:http';
import zlib from 'node:zlib';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';

const require = createRequire(
  new URL(
    '../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json',
    import.meta.url,
  ),
);
const WebSocket = require('ws');

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// --- Minimal PNG writer (solid colour, RGBA8, filter None) ---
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
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}
const PNG_100 = solidPng(100, 100, 255, 0, 0);

// --- Minimal PNG decoder (RGBA8, non-interlaced) ---
// Veyra's encoder emits RGBA 8-bit; the decoder asserts
// that from IHDR and handles all five filter types.
function decodePng(buf) {
  if (buf.length < 8 || buf.readUInt32BE(0) !== 0x89504e47 || buf.readUInt32BE(4) !== 0x0d0a1a0a) {
    throw new Error('not a PNG');
  }
  let off = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  const idat = [];
  while (off + 8 <= buf.length) {
    const len = buf.readUInt32BE(off);
    const type = buf.toString('ascii', off + 4, off + 8);
    const data = buf.subarray(off + 8, off + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
      if (data[12] !== 0) throw new Error(`interlaced PNG (method ${data[12]})`);
    } else if (type === 'IDAT') {
      idat.push(data);
    } else if (type === 'IEND') {
      break;
    }
    off += 12 + len;
  }
  if (bitDepth !== 8 || colorType !== 6) {
    throw new Error(`unsupported PNG: bitDepth=${bitDepth} colorType=${colorType} (want 8 / 6 RGBA)`);
  }
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const bpp = 4;
  const stride = width * bpp;
  const out = Buffer.alloc(height * stride);
  let pos = 0;
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a);
    const pb = Math.abs(p - b);
    const pc = Math.abs(p - c);
    return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
  };
  for (let y = 0; y < height; y++) {
    const filter = raw[pos++];
    const row = raw.subarray(pos, pos + stride);
    pos += stride;
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? out[y * stride + i - bpp] : 0;
      const b = y > 0 ? out[(y - 1) * stride + i] : 0;
      const c = y > 0 && i >= bpp ? out[(y - 1) * stride + i - bpp] : 0;
      const v = row[i];
      let rec;
      switch (filter) {
        case 0: rec = v; break;
        case 1: rec = v + a; break;
        case 2: rec = v + b; break;
        case 3: rec = v + ((a + b) >> 1); break;
        case 4: rec = v + paeth(a, b, c); break;
        default: throw new Error(`unknown PNG filter ${filter}`);
      }
      out[y * stride + i] = rec & 0xff;
    }
  }
  return { width, height, rgba: out };
}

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

const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

const assert = (cond, message) => {
  if (!cond) fail(message);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  assert(page, 'a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    }
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      ws.send(JSON.stringify({ id: mid, method, params }));
    });
  const evalJs = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
    });
    assert(
      reply.result?.result?.value !== undefined,
      `evaluate failed: ${JSON.stringify(reply).slice(0, 400)}`,
    );
    return reply.result.result.value;
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  // Let the load + image fetches settle (same wait the
  // other CDP gates use for subresource fixtures).
  await new Promise((r) => setTimeout(r, 1500));

  // Step 1: box parity img vs input for every case.
  const boxes = await evalJs(`(() => {
    const ids = ['img','inp','img404','inp404','inpnosrc','inpw','imgw','inpcss','imgcss','inptext'];
    const out = {};
    for (const id of ids) {
      const el = document.getElementById(id);
      const r = el.getBoundingClientRect();
      out[id] = { x: r.x, y: r.y, w: r.width, h: r.height };
    }
    return out;
  })()`);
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
    inptext: [160, 19.2],
  };
  const approx = (a, b) => Math.abs(a - b) <= 0.05;
  for (const [id, [w, h]] of Object.entries(want)) {
    const got = boxes[id];
    assert(
      approx(got.w, w) && approx(got.h, h),
      `#${id}: expected ${w}x${h}, got ${got.w}x${got.h}`,
    );
  }
  console.error('[cdp-image-input] boxes OK');

  // Step 2: the image PAINTS at the input's box. Clip the
  // screenshot to the input's rect and to the img's rect,
  // decode both PNGs, and assert a grid of sampled pixels is
  // the image's red (255,0,0) — not the white page
  // background. (The input's rect is 100x100 at positive y
  // thanks to the 120px spacer div — inline replaced
  // elements sit on the baseline, so a shorter spacer would
  // put the rect's top above the viewport and the clip would
  // intersect to ~33px tall; the clip is exactly the box.)
  const checkPaints = async (id) => {
    const b = boxes[id];
    assert(b.w > 0 && b.h > 0, `#${id} has a zero box, cannot screenshot`);
    const shot = await send('Page.captureScreenshot', {
      format: 'png',
      clip: { x: b.x, y: b.y, width: b.w, height: b.h, scale: 1 },
    });
    assert(shot.result?.data, `screenshot for #${id}: ${JSON.stringify(shot).slice(0, 300)}`);
    const png = decodePng(Buffer.from(shot.result.data, 'base64'));
    // M26 rule: the server snaps the float clip to an integer
    // rect (floor origin, ceil far edge), so a fractional box
    // (here y is x.8, the 12.8px baseline offset) yields a
    // screenshot up to 1px larger per axis. Assert the
    // snapped size exactly, then sample in BOX-relative
    // coordinates so every sample stays inside the box.
    const ex = Math.floor(b.x);
    const ey = Math.floor(b.y);
    const ew = Math.ceil(b.x + b.w) - ex;
    const eh = Math.ceil(b.y + b.h) - ey;
    assert(
      png.width === ew && png.height === eh,
      `#${id} screenshot is ${png.width}x${png.height}, want snapped ${ew}x${eh} (box ${b.w}x${b.h} at ${b.x},${b.y})`,
    );
    // 5x5 grid over the BOX (fractions 0.1..0.9), mapped
    // into screenshot pixels via the floored origin.
    let red = 0;
    let total = 0;
    for (let gy = 0; gy < 5; gy++) {
      for (let gx = 0; gx < 5; gx++) {
        const px = Math.floor(b.x - ex + ((gx + 0.5) / 5) * b.w);
        const py = Math.floor(b.y - ey + ((gy + 0.5) / 5) * b.h);
        const o = (py * png.width + px) * 4;
        total++;
        if (
          Math.abs(png.rgba[o] - 255) <= 5 &&
          png.rgba[o + 1] <= 5 &&
          png.rgba[o + 2] <= 5 &&
          png.rgba[o + 3] >= 250
        ) {
          red++;
        }
      }
    }
    assert(
      red === total,
      `#${id} paint: ${red}/${total} sampled pixels are red (want all red)`,
    );
    console.error(`[cdp-image-input] paint #${id} OK (${red}/${total} red)`);
  };
  await checkPaints('inp');
  await checkPaints('img');

  console.log(JSON.stringify({ ok: true, steps: 2 }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(String(e && e.message ? e.message : e));
}
