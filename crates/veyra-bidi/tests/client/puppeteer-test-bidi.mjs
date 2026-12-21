// Fase 3 Puppeteer gate (M22): the REAL puppeteer-core client
// against the REAL BiDi server — connect (WebDriver BiDi) ->
// newPage -> goto the local fixture -> evaluate 1+1 === 2 ->
// title -> screenshot (PNG magic + non-trivial length).
//
// Strict: ANY step failing exits non-zero with the error on
// stderr (unlike the Fase 0 capture script, whose steps were
// isolated in try/catch). The only thing printed to stdout is
// the one-line JSON summary, which the Rust integration test
// (`puppeteer_flow`) parses and asserts on.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-test-bidi.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra BiDi Fixture</title>' +
  '<body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF">' +
  '<div style="width:100px;height:100px;background:#FF4136"></div>' +
  '</div></body>';

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });
  console.error(`[puppeteer-test] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();
    await page.goto(fixtureUrl, { timeout: 10000, waitUntil: 'domcontentloaded' });
    const value = await page.evaluate('1+1');
    if (value !== 2) fail(`evaluate 1+1 returned ${JSON.stringify(value)}, expected 2`);
    const title = await page.title();
    if (title !== 'Veyra BiDi Fixture') fail(`title is ${JSON.stringify(title)}`);
    const shot = await page.screenshot({ encoding: 'binary' });
    const pngMagic = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    if (!Buffer.from(shot.subarray(0, 8)).equals(pngMagic)) {
      fail('screenshot is not a PNG (bad magic bytes)');
    }
    if (shot.length < 1000) fail(`screenshot is suspiciously short: ${shot.length} bytes`);
    console.error(`[puppeteer-test] screenshot ${shot.length} bytes, PNG magic OK`);
    console.log(JSON.stringify({ ok: true, evaluate: value, title }));
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // The server may already be gone (browser.close shuts
        // it down); the child kill below covers the rest.
      }
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[puppeteer-test] FAILED: ${err.message}`);
  process.exit(1);
});
