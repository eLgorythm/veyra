// Fase 0 Playwright attach probe (playwright-core 1.65.0).
//
// QUESTION: can Playwright attach to an ARBITRARY WebDriver BiDi
// endpoint (Veyra's `veyra bidi` server)? The public API has
// `chromium.connectOverCDP` (CDP only) and BiDi *launch* channels
// (`bidi-chromium`, `moz-firefox*`) that spawn a REAL Chrome /
// Firefox binary — neither is "connect to this BiDi URL".
//
// This script tries the only plausible candidate from the plan:
// point a Firefox BiDi launch at the Veyra binary
// (`firefox.launch({ channel: 'moz-firefox', executablePath })`)
// and, for completeness, the Chromium BiDi launch
// (`chromium.launch({ channel: 'bidi-chromium', executablePath })`).
// Both are EXPECTED to fail (Veyra is neither Firefox nor Chrome
// and takes neither browser's CLI args) — the outcome is recorded
// verbatim either way. A failure here = the GAP the plan names:
// Playwright cannot attach to an arbitrary BiDi endpoint in this
// version, and the Fase 3 second gate becomes the raw-WS BiDi
// client.
//
// Usage: node capture-playwright-bidi.mjs [veyra-binary]
//   default binary: ../../../../target/debug/veyra
// Playwright is imported from the M21 install (reused, not
// re-installed): ../../../veyra-devtools/tests/client/node_modules/playwright-core

import { chromium, firefox } from '../../../veyra-devtools/tests/client/node_modules/playwright-core/index.mjs';

const veyraBin = process.argv[2] || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

console.log(`[capture] veyra binary: ${veyraBin}`);

async function attempt(name, fn) {
  try {
    const browser = await Promise.race([
      fn(),
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error('launch timeout 20000ms')), 20000),
      ),
    ]);
    console.log(`[capture] ${name}: LAUNCHED (unexpected)`);
    try {
      await browser.close();
    } catch {}
  } catch (err) {
    console.log(`[capture] ${name}: FAILED: ${String(err.message).split('\n')[0]}`);
  }
}

await attempt('firefox moz-firefox @ veyra', () =>
  firefox.launch({ channel: 'moz-firefox', executablePath: veyraBin }),
);
await attempt('chromium bidi-chromium @ veyra', () =>
  chromium.launch({ channel: 'bidi-chromium', executablePath: veyraBin }),
);

console.log('[capture] done');
