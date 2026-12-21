// Gate (testgaps T-02, CDP): image decoding via `<img>` —
// naturalWidth / naturalHeight / complete.
// Image decoding is PARTIAL with only `cargo test -p veyra-resource`
// as evidence; no page-level test asserted a decoded image before.
// The surface exists: `image 0.25` decodes PNG/JPEG/GIF/WebP to
// RGBA8 (`veyra-resource/src/image.rs`), `decode_data_image`
// (:111) + `load_images` (`veyra-engine-api/src/lib.rs:208,1917`);
// `<img>` exposes src / complete / naturalWidth / naturalHeight
// (M54, `veyra-js/src/bindings.rs:2470-2545`; `complete` is true
// when the URL is in the tab image-state map as Loaded OR Failed;
// `naturalWidth` is the intrinsic width when Loaded, else 0).
//
// The images are 1x1, generated with PIL and verified to decode
// (PNG red, JPEG green, GIF blue, WebP red). They sit in the
// INITIAL fixture HTML so the engine's load_images pass picks
// them up at parse time; the test polls `complete` (deadline
// 10 s per image) instead of assuming synchronous decode.
//
// Usage: node playwright-img-decode.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const PNG_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC';
const JPEG_B64 =
  '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAABAAEDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwDWooor80PyA//Z';
const GIF_B64 = 'R0lGODdhAQABAIEAAAAA/wAAAAAAAAAAACwAAAAAAQABAAAIBAABBAQAOw==';
const WEBP_B64 =
  'UklGRjwAAABXRUJQVlA4IDAAAADQAQCdASoBAAEAAUAmJaACdLoB+AADsAD+8ut//NgVzXPv9//S4P0uD9Lg/9KQAAA=';

const IMAGES = {
  '/red.png': ['image/png', PNG_B64],
  '/green.jpg': ['image/jpeg', JPEG_B64],
  '/blue.gif': ['image/gif', GIF_B64],
  '/red.webp': ['image/webp', WEBP_B64],
};

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Image Decode Fixture</title></head>' +
  '<body style="margin:0">' +
  `<img id="data-png" src="data:image/png;base64,${PNG_B64}">` +
  '<img id="data-broken" src="data:image/png;base64,AAAA">' +
  '<img id="http-png" src="/red.png">' +
  '<img id="http-jpg" src="/green.jpg">' +
  '<img id="http-gif" src="/blue.gif">' +
  '<img id="http-webp" src="/red.webp">' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const hit = IMAGES[url.pathname];
  if (hit) {
    res.writeHead(200, { 'content-type': hit[0] });
    res.end(Buffer.from(hit[1], 'base64'));
    return;
  }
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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-img-decode] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // Poll all six images until every one reports complete
    // (deadline 10 s), then read complete:naturalWidth:
    // naturalHeight for each.
    const states = await page.evaluate(async () => {
      const ids = ['data-png', 'data-broken', 'http-png', 'http-jpg', 'http-gif', 'http-webp'];
      const deadline = Date.now() + 10_000;
      const all = () => ids.map((id) => document.getElementById(id));
      while (!all().every((img) => img.complete) && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, 50));
      }
      return ids
        .map((id) => {
          const img = document.getElementById(id);
          return `${id}=${img.complete}:${img.naturalWidth}:${img.naturalHeight}`;
        })
        .join(' ');
    });
    const state = Object.fromEntries(
      states.split(' ').map((s) => {
        const [id, v] = s.split('=');
        return [id, v];
      }),
    );

    eq(state['data-png'], 'true:1:1', '1 data-URI PNG 1x1 decodes');
    eq(state['data-broken'], 'true:0:0', '2 broken data-URI: complete, zero size');
    eq(state['http-png'], 'true:1:1', '3 HTTP PNG decodes');
    eq(state['http-jpg'], 'true:1:1', '4 HTTP JPEG decodes');
    eq(state['http-gif'], 'true:1:1', '5 HTTP GIF decodes');
    eq(state['http-webp'], 'true:1:1', '6 HTTP WebP decodes');
    passed = 6;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-img-decode] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
