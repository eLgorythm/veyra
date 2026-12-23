// Gate (testgaps T-12, CDP): `<template>` content is parsed as
// direct children (documented deviation).
// There are no template insertion modes
// (`veyra-dom/src/tree_builder.rs:10,44-49`); the content is
// parsed as the template element's direct children. No
// page-level gate asserted this before.
//
// Assertions: the template's children ARE its content (one
// child div); `template.content` is `undefined` (no content
// fragment); `getElementById` FINDS the content (the
// simplified-mode deviation — in a real browser the content
// lives in a separate fragment and is not in the document);
// the content div's parent IS the template element.
//
// Usage: node playwright-template.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra template Fixture</title></head>' +
  '<body style="margin:0">' +
  '<template id="t"><div id="inner">hi</div></template>' +
  '<div id="after">x</div>' +
  '</body></html>';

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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-template] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    eq(
      await page.evaluate(() => {
        const t = document.getElementById('t');
        return t.children.length + ':' + t.children[0].id;
      }),
      '1:inner',
      '1 template children are its content',
    );
    eq(
      await page.evaluate(() => String(document.getElementById('t').content)),
      '[object DocumentFragment]',
      '2 template.content is a DocumentFragment (M232)',
    );
    eq(
      await page.evaluate(() => String(document.getElementById('inner') !== null)),
      'true',
      '3 getElementById FINDS the content (deviation pinned)',
    );
    eq(
      await page.evaluate(() => document.getElementById('inner').parentElement.id),
      't',
      '4 content div parent is the template element',
    );
    passed = 4;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-template] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
