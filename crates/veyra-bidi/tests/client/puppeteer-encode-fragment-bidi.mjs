// Gate (M183, BiDi): encode_fragment keep-set. Twin of playwright-encode-fragment.mjs. nd: nd1, nd2.
import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const fixture = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>Hash Main</title><body>hi</body>');});
await new Promise(r=>fixture.listen(0,'127.0.0.1',r));
const base=`http://127.0.0.1:${fixture.address().port}`;
const sleep=ms=>new Promise(r=>setTimeout(r,ms));

const server = spawn(veyraBin, ['bidi','--port','0'], {stdio:['ignore','pipe','pipe']});
let serverOut=''; server.stdout.on('data',d=>{serverOut+=d;}); server.stderr.on('data',()=>{});
const wsUrl = await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error('no ws: '+serverOut)),10000);const poll=()=>{const m=serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(poll,50);};poll();});
let passed=0;const failures=[];
const check=async(step,fn,expected)=>{try{const got=await fn();if(got!==expected){failures.push(step);console.error(`FAIL ${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);return;}passed+=1;console.error(`${step} OK`);}catch(e){failures.push(step);console.error(`FAIL ${step}: ${e.message}`);}};

try {
  const browser = await puppeteer.connect({browserWSEndpoint:wsUrl,protocol:'webDriverBiDi'});
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });
    await check('nd1 title', async () => page.title(), 'Hash Main');
    await check('1 hash setter keeps #', async () => { await page.evaluate((v) => { location.hash = v; }, 'a#b'); await sleep(200); return page.evaluate(() => location.hash); }, '#a#b');
    await check('2 space quote angle backtick encoded', async () => { await page.evaluate((v) => { location.hash = v; }, 'a b"c<d>e`f'); await sleep(200); return page.evaluate(() => location.hash); }, '#a%20b%22c%3Cd%3Ee%60f');
    await check('3 braces pipe caret brackets kept', async () => { await page.evaluate((v) => { location.hash = v; }, '{x}|y^z[w]'); await sleep(200); return page.evaluate(() => location.hash); }, '#{x}|y^z[w]');
    await check('nd2 non-ascii utf8 encoded', async () => { await page.evaluate((v) => { location.hash = v; }, 'caf\u00e9'); await sleep(200); return page.evaluate(() => location.hash); }, '#caf%C3%A9');
    await check('4 href carries raw # fragment', async () => { await page.evaluate(() => { location.hash = 'x#y'; }); await sleep(200); return page.evaluate(() => location.href.endsWith('#x#y')); }, true);
  } finally { await page.close().catch(()=>{}); }
  await browser.close().catch(()=>{});
} catch(e){ failures.push('fatal: '+e.message); }
console.log(JSON.stringify({ok:failures.length===0,passed,failures}));
server.kill(); fixture.close();
process.exit(failures.length===0?0:1);
