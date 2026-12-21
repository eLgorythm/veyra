// Gate 2 (M24): the REAL puppeteer-core client against the REAL
// BiDi server — connect (WebDriver BiDi) -> newPage -> goto the
// local fixture -> evaluate an async function that checks the
// window EventTarget surface: `typeof window.addEventListener`
// / `CustomEvent`, a custom event dispatched at the window
// (listener fires with the right `detail` and `target ===
// window`), `removeEventListener` (no second fire), and a
// cancelable event + `preventDefault` (`dispatchEvent` returns
// `false`).
//
// The result is returned as a JSON string (not a plain object),
// so the gate does not depend on BiDi object serialization.
//
// Strict: ANY step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line JSON
// summary.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-test-window-events.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Veyra Window Events Fixture</title>' +
  '<body style="margin:0"><div id="a">hello</div></body>';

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
  console.error(`[puppeteer-test-window-events] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();
    await page.goto(fixtureUrl, { timeout: 10000, waitUntil: 'domcontentloaded' });
    const title = await page.title();
    if (title !== 'Veyra Window Events Fixture') fail(`title is ${JSON.stringify(title)}`);

    // Everything is synchronous (`dispatchEvent` fires listeners
    // inline), so a plain async function suffices — no microtask
    // awaits are needed here (unlike the MutationObserver gate).
    const raw = await page.evaluate(async () => {
      const out = {};
      out.addEventListenerFn = typeof window.addEventListener === 'function';
      out.removeEventListenerFn = typeof window.removeEventListener === 'function';
      out.dispatchEventFn = typeof window.dispatchEvent === 'function';
      out.eventFn = typeof Event === 'function';
      out.customEventFn = typeof CustomEvent === 'function';
      out.customInstanceofEvent = (new CustomEvent('x')) instanceof Event;

      let calls = 0;
      let seenDetail = null;
      let seenTargetIsWindow = false;
      const handler = (e) => {
        calls++;
        seenDetail = e.detail;
        seenTargetIsWindow = e.target === window;
      };
      window.addEventListener('pw-test', handler);
      out.dispatchReturned = window.dispatchEvent(
        new CustomEvent('pw-test', { detail: 7 }),
      );
      out.callsAfterDispatch = calls;
      out.seenDetail = seenDetail;
      out.seenTargetIsWindow = seenTargetIsWindow;

      window.removeEventListener('pw-test', handler);
      window.dispatchEvent(new CustomEvent('pw-test', { detail: 8 }));
      out.callsAfterRemove = calls;

      window.addEventListener('pw-cancel', (e) => e.preventDefault());
      out.cancelableReturned = window.dispatchEvent(
        new CustomEvent('pw-cancel', { cancelable: true }),
      );
      out.nonCancelableReturned = window.dispatchEvent(
        new CustomEvent('pw-cancel', { cancelable: false }),
      );
      return JSON.stringify(out);
    });
    const result = JSON.parse(raw);

    if (!result.addEventListenerFn) fail('window.addEventListener is not a function');
    if (!result.removeEventListenerFn) fail('window.removeEventListener is not a function');
    if (!result.dispatchEventFn) fail('window.dispatchEvent is not a function');
    if (!result.eventFn) fail('Event is not a function');
    if (!result.customEventFn) fail('CustomEvent is not a function');
    if (!result.customInstanceofEvent) fail('CustomEvent instance is not instanceof Event');
    if (result.dispatchReturned !== true) fail(`dispatchEvent returned ${result.dispatchReturned}, expected true`);
    if (result.callsAfterDispatch !== 1) fail(`listener fired ${result.callsAfterDispatch} times, expected 1`);
    if (result.seenDetail !== 7) fail(`listener saw detail ${result.seenDetail}, expected 7`);
    if (!result.seenTargetIsWindow) fail('listener saw target !== window');
    if (result.callsAfterRemove !== 1) fail(`listener fired after removeEventListener (${result.callsAfterRemove} calls)`);
    if (result.cancelableReturned !== false) fail(`cancelable dispatchEvent returned ${result.cancelableReturned}, expected false`);
    if (result.nonCancelableReturned !== true) fail(`non-cancelable dispatchEvent returned ${result.nonCancelableReturned}, expected true`);
    console.log(JSON.stringify({ ok: true, ...result }));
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
  console.error(`[puppeteer-test-window-events] FAILED: ${err.message}`);
  process.exit(1);
});
