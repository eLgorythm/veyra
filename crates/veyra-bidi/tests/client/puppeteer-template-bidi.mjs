// Gate (testgaps T-12, BiDi): `<template>` content is parsed as
// direct children (documented deviation).
// The BiDi twin of playwright-template.mjs; same assertions,
// driven over WebDriver BiDi. See that file for the evidence.
//
// Usage: node puppeteer-template-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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
const fixtureUrl = `http://127.0.0.1:${port}/`;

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
      console.error(`[puppeteer-template-bidi] ${step} OK`);
      passed += 1;
    };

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

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-template-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-template-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
