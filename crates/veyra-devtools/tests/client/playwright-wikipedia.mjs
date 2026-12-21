// Gate 1 (M44): Playwright over CDP against the REAL Wikipedia page.
// `page.goto` (default waitUntil 'load') must RESOLVE within 30 s —
// M43: it timed out at 10 s and really took 18.5 s. Exit 0 = goto
// resolved in < 30_000 ms; exit 1 = timeout or any other failure.
// stdout = one JSON object with the measured ms (the number is the
// gate; the 5 s "informative target" from the plan is NOT a
// pass/fail line — report the real number).
//
// Parent decision 2026-12-02 (after re-run 6 closed): the 10 s budget
// no longer fits current network/host conditions — goto-DCL alone
// measured 9,589 ms (CDP) / 10,847 ms (BiDi) in re-run 6, and the gate
// failed 3x on the 10 s timeout while the 30 s probe passed at
// 12,606 ms / bodyChars 146,853 (= M160 baseline). The budget measures
// network weather, not engine behaviour; the gate's purpose (Wikipedia
// loads, renders, bodyChars match) is still proven at 30 s.
// Harness-only change: no engine code, no assertion changed.
//
// Usage: node playwright-wikipedia.mjs

import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

// M44: `VEYRA_BIN` overrides the binary (default: the debug
// build) so the same gate can check the release build too.
const veyraBin =
  process.env.VEYRA_BIN ??
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const WIKI_URL = 'https://en.wikipedia.org/wiki/Internet';
const TIMEOUT = 30_000;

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
  process.exit(1);
};

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const page = await browser.newPage();
  const t0 = Date.now();
  await page.goto(WIKI_URL, { timeout: TIMEOUT });
  const ms = Date.now() - t0;
  const title = await page.title({ timeout: TIMEOUT });
  // Body text via textContent: Element.innerText does not exist
  // yet (M45) — length only, as a sanity check the page loaded.
  const bodyChars = await page.evaluate(
    () => (document.body ? document.body.textContent.length : 0),
    { timeout: TIMEOUT },
  );
  const result = { ok: ms < TIMEOUT, ms, title, bodyChars, url: WIKI_URL };
  console.log(JSON.stringify(result));
  await browser.close();
  server.kill('SIGTERM');
  process.exit(result.ok ? 0 : 1);
} catch (e) {
  fail(`goto failed: ${String(e?.message ?? e)}`);
}
