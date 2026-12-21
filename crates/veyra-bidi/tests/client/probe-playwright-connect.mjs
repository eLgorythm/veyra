// Fase 0 negative probe — `firefox.connect()` BUKAN jalur BiDi.
//
// KOREKSI (terverifikasi dari dokumentasi Playwright, 04:31 WIB):
// `browserType.connect()` / `firefox.connect({ wsEndpoint })` nempel
// ke Playwright SERVER (protokol Playwright sendiri, endpoint dari
// `browserServer.wsEndpoint()` hasil `launchServer`) — BUKAN ke
// endpoint BiDi browser. Kalau diarahkan ke endpoint BiDi Veyra,
// yang dikirim adalah pesan protokol Playwright, BUKAN `session.new`.
//
// Probe ini membuktikannya secara empiris: server WS mentah (bukan
// Veyra) di 127.0.0.1:9334 yang TIDAK menjawab apa-apa — hanya
// mencatat verbatim setiap pesan yang dikirim `firefox.connect()`.
// Hasil yang diharapkan: pesan pertama adalah protokol Playwright
// (`{"guid": ..., "method": "initialize", ...}` atau sejenisnya),
// BUKAN `session.new`. Itu hasil NEGATIF yang tercatat —
// `firefox.connect()` TIDAK BOLEH dijadikan kandidat attach ke
// endpoint BiDi arbitrer.
//
// Bandingkan dengan klien BiDi ASLI (Puppeteer, §2.1): pesan
// pertamanya adalah pesan BiDi (`session.status` id 1, lalu
// `session.new` id 2 — `session.new` yang menuntut jawaban sukses
// + sessionId nyata).
//
// Playwright diimpor dari install M21 (dipakai ulang):
// ../../../veyra-devtools/tests/client/node_modules/playwright-core
// `ws` juga dari install itu (8.22.1).
//
// Usage: node probe-playwright-connect.mjs
// Log mentah: /tmp/m22-f0/playwright-connect.log

import { createRequire } from 'node:module';
import fs from 'node:fs';
import { firefox } from '../../../veyra-devtools/tests/client/node_modules/playwright-core/index.mjs';

const require = createRequire(import.meta.url);
const { WebSocketServer } = require('ws'); // local node_modules (dep puppeteer-core)

const PORT = 9334;
const LOG = '/tmp/m22-f0/playwright-connect.log';
const logLines = [];
function log(line) {
  logLines.push(line);
  console.log(line);
}

const wss = new WebSocketServer({ host: '127.0.0.1', port: PORT });
await new Promise((resolve) => wss.on('listening', resolve));
log(`[probe] raw WS server listening on 127.0.0.1:${PORT} (logs only, never replies)`);

wss.on('connection', (ws) => {
  log('[probe] WS connection opened');
  ws.on('message', (data) => {
    log(`[probe] MSG ${data.toString()}`);
  });
  ws.on('close', (code) => log(`[probe] WS closed code=${code}`));
  ws.on('error', (err) => log(`[probe] WS error: ${err.message}`));
});

try {
  const browser = await Promise.race([
    firefox.connect({ wsEndpoint: `ws://127.0.0.1:${PORT}/`, timeout: 5000 }),
    new Promise((_, reject) =>
      setTimeout(() => reject(new Error('probe timeout 8000ms')), 8000),
    ),
  ]);
  log('[probe] firefox.connect: CONNECTED (unexpected — this would mean it speaks BiDi)');
  try {
    await browser.close();
  } catch {}
} catch (err) {
  log(`[probe] firefox.connect: FAILED: ${String(err.message).split('\n')[0]}`);
}

// Beri waktu pesan-pesan yang mungkin masih di jalan, lalu tutup.
await new Promise((r) => setTimeout(r, 1000));
wss.close();
fs.writeFileSync(LOG, logLines.join('\n') + '\n');
log(`[probe] raw log: ${LOG}`);
log('[probe] done');
