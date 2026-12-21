// M132 gate — Element.classList (Tier 1 DOMTokenList), permanent regression.
// Finding: Testing #3 JS-compat DEFERRED `classList` — the engine had no
// `classList` accessor at all (M129 closed `outerHTML` + `XMLSerializer`,
// leaving this as the next DEFERRED item). M132 binds a LIVE,
// identity-stable `DOMTokenList`-like object as a `JsProxy` with six
// traps, following the M95 `Element.style` cached-proxy precedent
// (one proxy per element, cached in `__veyra_refs`, shared proto);
// the `class` attribute is the source of truth, read fresh on every
// call, and mutations write via `set_attribute` + `mark_mutated` +
// a `MutationEvent::Attributes` record like `setAttribute` does.
// Spec proof (live DOM Standard, crawled 2026-11-23): update steps
// re-serialize the whole attribute (ordered-set serializer, DOM
// §1.2 — single U+0020 joins), serialize steps read the attribute
// verbatim; empty token → SyntaxError, ASCII-whitespace token →
// InvalidCharacterError; `contains` does NOT validate (false, never
// a throw); `add`/`remove` validate ALL args before mutating
// (atomic); `replace` follows the Infra ordered-set replace rule
// (new ends up at min(index(old), index(new))). Tier 2
// (`entries`/`keys`/`values`/`forEach`) is DEFERRED — not gated.
// Fixture: loopback `http` server only (no live network).
// Exit 0 = all 16 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-class-list-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!DOCTYPE html><html><head><title>ClassList Page</title></head><body>' +
  '<div id="a" class="a b c"></div><div id="b"></div>' +
  '<p id="c">text</p>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[class-list-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(t); resolve(m[1]); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  // On the unmodified tree every evaluate that touches `classList`
  // returns `undefined` (no accessor); a throwing evaluate must fail
  // its check, not abort the script — the negative control needs
  // per-check results. Every evaluate races a 10 s watchdog so a
  // hung engine fails the check instead of hanging the gate.
  const evalSafe = async (fn) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  await page.goto(fixtureUrl);

  // 1. Present, an object, non-null.
  const r1 = await evalSafe(() => {
    const l = document.getElementById('a').classList;
    return { type: typeof l, isNull: l === null, isUndef: l === undefined };
  });
  const v1 = r1.value || {};
  check('1 classList present object non-null',
    r1.ok && v1.type === 'object' && v1.isNull === false && v1.isUndef === false,
    r1.ok ? JSON.stringify(v1) : `threw: ${JSON.stringify(r1.error)}`);

  // 2. length + value for "a b c".
  const r2 = await evalSafe(() => {
    const l = document.getElementById('a').classList;
    return { length: l.length, value: l.value };
  });
  const v2 = r2.value || {};
  check('2 length 3 + value "a b c"',
    r2.ok && v2.length === 3 && v2.value === 'a b c',
    r2.ok ? JSON.stringify(v2) : `threw: ${JSON.stringify(r2.error)}`);

  // 3. add (one + several + duplicate) + contains + remove (present + absent).
  const r3 = await evalSafe(() => {
    const l = document.getElementById('b').classList;
    l.add('p');
    l.add('q', 'r');
    l.add('p');
    const afterAdd = { length: l.length, hasP: l.contains('p'), hasR: l.contains('r'), hasZ: l.contains('z') };
    l.remove('q');
    const afterRemove = { length: l.length, hasQ: l.contains('q') };
    l.remove('zz');
    return { afterAdd, afterRemove, finalLength: l.length };
  });
  const v3 = r3.value || {};
  check('3 add/contains/remove',
    r3.ok &&
    v3.afterAdd?.length === 3 && v3.afterAdd?.hasP === true &&
    v3.afterAdd?.hasR === true && v3.afterAdd?.hasZ === false &&
    v3.afterRemove?.length === 2 && v3.afterRemove?.hasQ === false &&
    v3.finalLength === 2,
    r3.ok ? JSON.stringify(v3) : `threw: ${JSON.stringify(r3.error)}`);

  // 4. toggle returns + force.
  const r4 = await evalSafe(() => {
    const l = document.getElementById('b').classList;
    const t1 = l.toggle('m');
    const has1 = l.contains('m');
    const t2 = l.toggle('m');
    const has2 = l.contains('m');
    const t3 = l.toggle('m', true);
    const t4 = l.toggle('m', true);
    const t5 = l.toggle('m', false);
    const t6 = l.toggle('m', false);
    return { t1, has1, t2, has2, t3, t4, t5, t6 };
  });
  const v4 = r4.value || {};
  check('4 toggle returns + force',
    r4.ok && v4.t1 === true && v4.has1 === true && v4.t2 === false &&
    v4.has2 === false && v4.t3 === true && v4.t4 === true &&
    v4.t5 === false && v4.t6 === false,
    r4.ok ? JSON.stringify(v4) : `threw: ${JSON.stringify(r4.error)}`);

  // 5. replace: present → true + position kept; absent → false + unchanged.
  const r5 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    const l = el.classList;
    const ok1 = l.replace('b', 'x');
    const val1 = l.value;
    const ok2 = l.replace('z', 'w');
    const val2 = l.value;
    // Infra replace: new already present later → takes old's slot.
    const ok3 = l.replace('a', 'c');
    const val3 = l.value;
    return { ok1, val1, ok2, val2, ok3, val3 };
  });
  const v5 = r5.value || {};
  check('5 replace present/absent/infra-position',
    r5.ok && v5.ok1 === true && v5.val1 === 'a x c' &&
    v5.ok2 === false && v5.val2 === 'a x c' &&
    v5.ok3 === true && v5.val3 === 'c x',
    r5.ok ? JSON.stringify(v5) : `threw: ${JSON.stringify(r5.error)}`);

  // 6. item() + indexed access.
  // 6. item() + indexed access. NOTE: `l[3]` is asserted via a
  // TOP-LEVEL evaluate, not nested in the object below — the
  // BiDi inline serializer (M23 `serialize_object`) turns an
  // `undefined`-valued object PROPERTY into JSON `null`
  // (serde_json has no `undefined`; proven by scratch probe:
  // `({x: undefined})` → `{x: null}` over BiDi, while a
  // top-level `undefined` survives). That is a generic,
  // pre-existing BiDi serialization limitation, NOT a classList
  // defect — the engine returns `undefined` (engine test
  // `item_and_indexed_access` + the probe's top-level read).
  const r6 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    const l = el.classList;
    return {
      item0: l.item(0), item1: l.item(1), item2: l.item(2),
      item3: l.item(3), itemNeg: l.item(-1),
      idx0: l[0], idx2: l[2],
    };
  });
  const v6 = r6.value || {};
  const r6b = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    return el.classList[3] === undefined;
  });
  check('6 item() + indexed access',
    r6.ok && r6b.ok && r6b.value === true &&
    v6.item0 === 'a' && v6.item1 === 'b' && v6.item2 === 'c' &&
    v6.item3 === null && v6.itemNeg === null &&
    v6.idx0 === 'a' && v6.idx2 === 'c',
    r6.ok ? JSON.stringify({ ...v6, idx3TopLevel: r6b.value }) : `threw: ${JSON.stringify(r6.error)}`);

  // 7. for...of, spread, Array.from.
  const r7 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    const l = el.classList;
    const viaFor = [];
    for (const t of l) viaFor.push(t);
    return { viaFor, viaSpread: [...l], viaArrayFrom: Array.from(l) };
  });
  const v7 = r7.value || {};
  check('7 iteration: for...of / spread / Array.from',
    r7.ok &&
    JSON.stringify(v7.viaFor) === '["a","b","c"]' &&
    JSON.stringify(v7.viaSpread) === '["a","b","c"]' &&
    JSON.stringify(v7.viaArrayFrom) === '["a","b","c"]',
    r7.ok ? JSON.stringify(v7) : `threw: ${JSON.stringify(r7.error)}`);

  // 8. toString() === value; the value setter writes the attribute raw.
  const r8 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    const l = el.classList;
    const strEq = l.toString() === l.value;
    l.value = 'p q';
    return { strEq, className: el.className, length: l.length, value: l.value };
  });
  const v8 = r8.value || {};
  check('8 toString() === value; value setter',
    r8.ok && v8.strEq === true && v8.className === 'p q' &&
    v8.length === 2 && v8.value === 'p q',
    r8.ok ? JSON.stringify(v8) : `threw: ${JSON.stringify(r8.error)}`);

  // 9. Liveness A: attribute → list.
  const r9 = await evalSafe(() => {
    const el = document.getElementById('b');
    el.className = '';
    const l = el.classList;
    el.className = 'm n';
    const afterClassName = { length: l.length, hasN: l.contains('n') };
    el.setAttribute('class', 'z');
    const afterSetAttr = { length: l.length, value: l.value };
    el.removeAttribute('class');
    const afterRemoveAttr = { length: l.length, value: l.value };
    return { afterClassName, afterSetAttr, afterRemoveAttr };
  });
  const v9 = r9.value || {};
  check('9 liveness A: className/setAttribute/removeAttribute → list',
    r9.ok &&
    v9.afterClassName?.length === 2 && v9.afterClassName?.hasN === true &&
    v9.afterSetAttr?.length === 1 && v9.afterSetAttr?.value === 'z' &&
    v9.afterRemoveAttr?.length === 0 && v9.afterRemoveAttr?.value === '',
    r9.ok ? JSON.stringify(v9) : `threw: ${JSON.stringify(r9.error)}`);

  // 10. Liveness B: list → attribute.
  const r10 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'x y';
    el.classList.add('k');
    const afterAdd = { className: el.className, attr: el.getAttribute('class') };
    el.classList.remove('k');
    const afterRemove = { className: el.className, attr: el.getAttribute('class') };
    return { afterAdd, afterRemove };
  });
  const v10 = r10.value || {};
  check('10 liveness B: list → className/getAttribute',
    r10.ok &&
    v10.afterAdd?.className === 'x y k' && v10.afterAdd?.attr === 'x y k' &&
    v10.afterRemove?.className === 'x y' && v10.afterRemove?.attr === 'x y',
    r10.ok ? JSON.stringify(v10) : `threw: ${JSON.stringify(r10.error)}`);

  // 11. Identity: same object across a className write.
  // The `present` guard keeps this check discriminating on
  // the unmodified tree: without it, `undefined === undefined`
  // would pass vacuously (negctl lesson — first run passed
  // 11 + 15 at 2/16).
  const r11 = await evalSafe(() => {
    const el = document.getElementById('a');
    const present = typeof el.classList === 'object' && el.classList !== null;
    const l1 = el.classList;
    el.className = 'p';
    const l2 = el.classList;
    return { present, same: l1 === l2, sameAsProp: l1 === el.classList };
  });
  const v11 = r11.value || {};
  check('11 identity === across className write',
    r11.ok && v11.present === true && v11.same === true && v11.sameAsProp === true,
    r11.ok ? JSON.stringify(v11) : `threw: ${JSON.stringify(r11.error)}`);

  // 12. Invalid tokens throw (empty → SyntaxError, whitespace →
  // InvalidCharacterError) and the list is UNCHANGED; `contains`
  // does NOT validate (false, never a throw). `add` with one bad
  // arg among several is atomic: nothing is added.
  const r12 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'x y';
    const l = el.classList;
    const names = {};
    const tryName = (fn) => { try { fn(); return 'no-throw'; } catch (e) { return e.name; } };
    names.addEmpty = tryName(() => l.add(''));
    names.addSpace = tryName(() => l.add('p q'));
    names.removeEmpty = tryName(() => l.remove(''));
    names.toggleSpace = tryName(() => l.toggle('p q'));
    names.replaceSpace = tryName(() => l.replace('x', 'p q'));
    const atomicBefore = l.value;
    names.addAtomic = tryName(() => l.add('new1', 'bad token'));
    const atomicAfter = l.value;
    const containsEmpty = l.contains('');
    const containsSpace = l.contains('p q');
    return {
      names, value: l.value, atomicBefore, atomicAfter,
      containsEmpty, containsSpace,
    };
  });
  const v12 = r12.value || {};
  check('12 invalid tokens throw + list unchanged; contains never throws',
    r12.ok &&
    v12.names?.addEmpty === 'SyntaxError' &&
    v12.names?.addSpace === 'InvalidCharacterError' &&
    v12.names?.removeEmpty === 'SyntaxError' &&
    v12.names?.toggleSpace === 'InvalidCharacterError' &&
    v12.names?.replaceSpace === 'InvalidCharacterError' &&
    v12.names?.addAtomic === 'InvalidCharacterError' &&
    v12.atomicBefore === 'x y' && v12.atomicAfter === 'x y' &&
    v12.value === 'x y' &&
    v12.containsEmpty === false && v12.containsSpace === false,
    r12.ok ? JSON.stringify(v12) : `threw: ${JSON.stringify(r12.error)}`);

  // 13. add() / remove() with zero args are no-ops.
  const r13 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a b c';
    const l = el.classList;
    l.add();
    const afterAdd = l.length;
    l.remove();
    return { afterAdd, afterRemove: l.length, value: l.value };
  });
  const v13 = r13.value || {};
  check('13 add()/remove() zero args no-op',
    r13.ok && v13.afterAdd === 3 && v13.afterRemove === 3 && v13.value === 'a b c',
    r13.ok ? JSON.stringify(v13) : `threw: ${JSON.stringify(r13.error)}`);

  // 14. Serialization pin: a mutation RE-SERIALIZES the whole
  // attribute (DOM §1.2 ordered-set serializer) — the double
  // space in "a  b" is normalized away by add('c').
  const r14 = await evalSafe(() => {
    const el = document.getElementById('a');
    el.className = 'a  b';
    el.classList.add('c');
    return { attr: el.getAttribute('class'), value: el.classList.value };
  });
  const v14 = r14.value || {};
  check('14 serialization pin: "a  b" + add(c) → "a b c"',
    r14.ok && v14.attr === 'a b c' && v14.value === 'a b c',
    r14.ok ? JSON.stringify(v14) : `threw: ${JSON.stringify(r14.error)}`);

  // 15. Non-elements stay undefined. The `elementPresent`
  // guard keeps this check discriminating on the unmodified
  // tree: without it, absence on non-elements would pass
  // vacuously when NOTHING has classList (negctl lesson).
  const r15 = await evalSafe(() => ({
    elementPresent: typeof document.getElementById('a').classList === 'object',
    textNode: document.getElementById('c').firstChild.classList === undefined,
    document: document.classList === undefined,
  }));
  const v15 = r15.value || {};
  check('15 non-elements: text node + document → undefined',
    r15.ok && v15.elementPresent === true && v15.textNode === true && v15.document === true,
    r15.ok ? JSON.stringify(v15) : `threw: ${JSON.stringify(r15.error)}`);

  // 16. Two elements are independent.
  const r16 = await evalSafe(() => {
    const a = document.getElementById('a');
    const b = document.getElementById('b');
    a.className = '';
    b.className = '';
    a.classList.add('only-a');
    const bHasA = b.classList.contains('only-a');
    b.classList.add('only-b');
    const aHasB = a.classList.contains('only-b');
    return { bHasA, aHasB, aVal: a.classList.value, bVal: b.classList.value };
  });
  const v16 = r16.value || {};
  check('16 two elements independent',
    r16.ok && v16.bHasA === false && v16.aHasB === false &&
    v16.aVal === 'only-a' && v16.bVal === 'only-b',
    r16.ok ? JSON.stringify(v16) : `threw: ${JSON.stringify(r16.error)}`);

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
