// Gate 2 (M53): a hand-written raw-WS BiDi client (Node's
// built-in global WebSocket, NO client library) proving
// `browsingContext.locateNodes` directly — the css/innerText
// proof that Puppeteer (Gate 1) never exercises, because
// Puppeteer never sends a css/xpath/innerText locateNodes
// call. Steps:
//   1. css matches + document order + maxNodeCount.
//   2. invalid css -> `invalid argument`.
//   3. innerText full / partial / ignoreCase / maxDepth.
//   4. context locator -> `{nodes: []}`.
//   5. xpath locates (M103 — the M53 rejection is gone);
//      accessibility locates (M164 — the M53 rejection is
//      gone too): role/name exact matching, case-sensitivity,
//      `invalid selector` / `invalid argument` shapes,
//      startNodes scoping, maxNodeCount, `generic`.
//   6. unknown context -> `no such browsing context`;
//      unknown locator type -> `invalid argument`.
//   7. startNodes scoping (sharedId shape AND handle shape).
//   8. sharedId round-trip: locate -> `script.callFunction`
//      with `{type:'node', sharedId}` as arg AND as `this` ->
//      the node's text; `script.disown` (object shape AND
//      bare-string shape) -> reuse fails `no such handle`.
//   9. `serializationOptions` maxDomDepth 0 vs 1 (children
//      absent vs present).
//  10. NodeProperties shape (nodeType, localName, attributes
//      as a MAP, namespaceURI, childNodeCount).
//  11. Tier 2: `script.evaluate` returning a DOM node yields
//      `{type:'node', sharedId}` (with handle); a plain object
//      stays an object.
//  12. M164: accessibility sharedId round-trip — a node
//      located by role+name is usable as a `script.callFunction`
//      argument (its `checked` property reads back).
//
// Strict: any step failing exits non-zero with the error on
// stderr. The only thing printed to stdout is the one-line
// JSON summary, which the Rust integration test
// (`raw_bidi_locate_nodes_flow`) parses and asserts on. The
// server is spawned here (debug `veyra bidi --port 0`) and
// killed in `finally`.
//
// Usage: node raw-bidi-locate-nodes.mjs
// Exit code 0 = every step passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><title>Locate</title>' +
  '<body><div id="x" class="box">Hello <span>World</span></div>' +
  '<ul id="list1"><li class="item">one</li><li class="item">two</li></ul>' +
  '<ul id="list2"><li class="item">three</li></ul>' +
  '<div id="a">Alpha</div>' +
  '<div id="nested"><p>Para One</p><p>Para Two</p></div>' +
  // M164 (§3 fixture, appended AFTER the M53 elements so the
  // existing step order expectations still hold): header with
  // an implicit `banner` role, two WPT `banner` divs, a
  // labelled button and a content-named button both called
  // "Save it", a labelled checkbox, a plain div, a
  // `display:none` banner, and an `#other` subtree for
  // startNodes scoping.
  '<header aria-label="Site header">H</header>' +
  '<div role="banner" aria-label="bar">B1</div>' +
  '<div role="banner" aria-label="bar">B2</div>' +
  '<button id="save" aria-label="Save it">Save</button>' +
  '<button>Save it</button>' +
  '<input type="checkbox" aria-label="Remember me">' +
  '<div id="plain">x</div>' +
  '<div role="banner" style="display:none" aria-label="hidden banner">HB</div>' +
  '<div id="other"><button id="otherbtn" aria-label="Other save">Other</button><span>other text</span></div></body>';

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
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const match = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });
  console.error(`[raw-bidi-locate-nodes] server at ${wsUrl}, fixture at ${fixtureUrl}`);

  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (msg) => {
    let value;
    try {
      value = JSON.parse(msg.data);
    } catch {
      return;
    }
    if (value.type === 'event') return;
    const entry = pending.get(value.id);
    if (entry) {
      pending.delete(value.id);
      entry(value);
    }
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('WebSocket connect failed'));
    setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10000);
  });

  function call(method, params = {}) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
      pending.set(id, (reply) => {
        clearTimeout(timeout);
        resolve(reply);
      });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  function expectSuccess(reply, method) {
    if (reply.type !== 'success') {
      throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  function expectError(reply, method, code) {
    if (reply.type !== 'error') {
      throw new Error(`${method} should have failed with ${code}, got: ${JSON.stringify(reply)}`);
    }
    if (reply.error !== code) {
      throw new Error(`${method} error is ${JSON.stringify(reply.error)}, expected ${code}: ${JSON.stringify(reply)}`);
    }
    return reply;
  }

  const locate = (context, locator, extra = {}) =>
    call('browsingContext.locateNodes', { context, locator, ...extra });

  try {
    expectSuccess(await call('session.status'), 'session.status');
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const created = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    );
    const context = created.context;
    if (typeof context !== 'string') fail(`browsingContext.create returned no context: ${JSON.stringify(created)}`);
    const nav = expectSuccess(
      await call('browsingContext.navigate', { context, url: fixtureUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );
    if (nav.url !== fixtureUrl) fail(`navigate returned url ${JSON.stringify(nav.url)}`);

    // 1. css matches + document order + maxNodeCount.
    const css = (sel) => ({ type: 'css', value: { value: sel } });
    const items = expectSuccess(await locate(context, css('li.item')), 'locateNodes css');
    if (!Array.isArray(items.nodes) || items.nodes.length !== 3) {
      fail(`css 'li.item' returned ${JSON.stringify(items.nodes)}, expected 3 nodes`);
    }
    for (const n of items.nodes) {
      if (n.type !== 'node' || typeof n.sharedId !== 'string' || !n.sharedId.startsWith('shared-')) {
        fail(`node is not a node RemoteValue: ${JSON.stringify(n)}`);
      }
      if (n.value.localName !== 'li' || n.value.attributes.class !== 'item') {
        fail(`node properties wrong: ${JSON.stringify(n.value)}`);
      }
    }
    // Order proven by resolving each sharedId through
    // callFunction and reading textContent.
    const texts = [];
    for (const n of items.nodes) {
      const out = expectSuccess(
        await call('script.callFunction', {
          target: { context },
          functionDeclaration: '(function(el){ return el.textContent; })',
          arguments: [{ type: 'node', sharedId: n.sharedId }],
          awaitPromise: false,
        }),
        'callFunction with node arg',
      );
      if (out.type !== 'success' || out.result.type !== 'string') {
        fail(`callFunction node-arg result wrong: ${JSON.stringify(out)}`);
      }
      texts.push(out.result.value);
    }
    if (texts.join(',') !== 'one,two,three') fail(`css order texts are ${JSON.stringify(texts)}`);
    const capped = expectSuccess(
      await locate(context, css('li.item'), { maxNodeCount: 2 }),
      'locateNodes maxNodeCount',
    );
    if (capped.nodes.length !== 2) fail(`maxNodeCount 2 returned ${capped.nodes.length} nodes`);

    // 2. invalid css -> invalid argument.
    expectError(await locate(context, css('div >>')), 'locateNodes invalid css', 'invalid argument');

    // 3. innerText full / partial / ignoreCase / maxDepth.
    const inner = (value, extra = {}) => ({ type: 'innerText', value: { value, ...extra } });
    const paraOne = expectSuccess(await locate(context, inner('Para One')), 'innerText full');
    if (paraOne.nodes.length !== 1 || paraOne.nodes[0].value.localName !== 'p') {
      fail(`innerText full 'Para One' returned ${JSON.stringify(paraOne.nodes)}`);
    }
    const para = expectSuccess(await locate(context, inner('Para', { matchType: 'partial' })), 'innerText partial');
    if (para.nodes.length !== 5) {
      fail(`innerText partial 'Para' returned ${para.nodes.length} nodes, expected 5 (html, body, #nested, p, p)`);
    }
    const alpha = expectSuccess(
      await locate(context, inner('alpha', { ignoreCase: true })),
      'innerText ignoreCase',
    );
    if (alpha.nodes.length !== 1 || alpha.nodes[0].value.attributes.id !== 'a') {
      fail(`innerText ignoreCase 'alpha' returned ${JSON.stringify(alpha.nodes)}`);
    }
    const alphaCase = expectSuccess(await locate(context, inner('alpha')), 'innerText case-sensitive');
    if (alphaCase.nodes.length !== 0) fail(`innerText case-sensitive 'alpha' returned ${alphaCase.nodes.length} nodes`);
    const shallow = expectSuccess(
      await locate(context, inner('Para One', { maxDepth: 3 })),
      'innerText maxDepth 3',
    );
    if (shallow.nodes.length !== 0) fail(`innerText maxDepth 3 returned ${shallow.nodes.length} nodes`);
    const deep = expectSuccess(
      await locate(context, inner('Para One', { maxDepth: 4 })),
      'innerText maxDepth 4',
    );
    if (deep.nodes.length !== 1) fail(`innerText maxDepth 4 returned ${deep.nodes.length} nodes, expected 1`);

    // 4. context locator -> empty.
    const ctx = expectSuccess(
      await locate(context, { type: 'context', value: { context } }),
      'locateNodes context',
    );
    if (!Array.isArray(ctx.nodes) || ctx.nodes.length !== 0) {
      fail(`context locator returned ${JSON.stringify(ctx.nodes)}, expected []`);
    }

    // 5. xpath now locates (M103 — the M53 rejection is gone).
    // The M164 fixture added five more divs after #nested, so
    // `//div` is 8 now; indices 0/2 are still #x/#nested.
    const xpathDiv = expectSuccess(
      await locate(context, { type: 'xpath', value: { value: '//div' } }),
      'locateNodes xpath',
    );
    if (
      xpathDiv.nodes.length !== 8 ||
      xpathDiv.nodes[0].value.attributes.id !== 'x' ||
      xpathDiv.nodes[2].value.attributes.id !== 'nested' ||
      xpathDiv.nodes[7].value.attributes.id !== 'other'
    ) {
      fail(`xpath '//div' returned ${JSON.stringify(xpathDiv.nodes)}, expected #x, #a, #nested, 2 banner divs, #plain, hidden banner, #other in order`);
    }

    // 5 (M164). accessibility locates — the M53 rejection is
    // gone; the arm reuses the M153 tree builder's computed
    // role + accessible name. Checks 1–12 of the plan §3.
    const ax = (value, extra = {}) => ({ type: 'accessibility', value, ...extra });
    const axTexts = async (nodes) => {
      const texts = [];
      for (const n of nodes) {
        const out = expectSuccess(
          await call('script.callFunction', {
            target: { context },
            functionDeclaration: '(function(el){ return el.textContent; })',
            arguments: [{ type: 'node', sharedId: n.sharedId }],
            awaitPromise: false,
          }),
          'callFunction with node arg',
        );
        texts.push(out.result.value);
      }
      return texts;
    };
    // 1. role-only: header (implicit banner) + both WPT divs
    // + the display:none banner — document order. The hidden
    // banner matching proves there is NO visibility filter.
    const banners = expectSuccess(await locate(context, ax({ role: 'banner' })), 'ax role banner');
    if (banners.nodes.length !== 4) {
      fail(`ax role 'banner' returned ${banners.nodes.length} nodes, expected 4: ${JSON.stringify(banners.nodes)}`);
    }
    if (
      banners.nodes[0].value.localName !== 'header' ||
      banners.nodes[0].value.attributes['aria-label'] !== 'Site header' ||
      banners.nodes[1].value.attributes['aria-label'] !== 'bar' ||
      banners.nodes[2].value.attributes['aria-label'] !== 'bar' ||
      banners.nodes[3].value.attributes['aria-label'] !== 'hidden banner'
    ) {
      fail(`ax role 'banner' nodes wrong: ${JSON.stringify(banners.nodes)}`);
    }
    const bannerTexts = await axTexts(banners.nodes);
    if (bannerTexts.join(',') !== 'H,B1,B2,HB') {
      fail(`ax role 'banner' texts are ${JSON.stringify(bannerTexts)}, expected ["H","B1","B2","HB"]`);
    }
    // 2. name-only: both buttons are called "Save it" — one
    // by aria-label, one by content.
    const saveIts = expectSuccess(await locate(context, ax({ name: 'Save it' })), 'ax name Save it');
    if (saveIts.nodes.length !== 2 || saveIts.nodes.some((n) => n.value.localName !== 'button')) {
      fail(`ax name 'Save it' returned ${JSON.stringify(saveIts.nodes)}, expected 2 buttons`);
    }
    if (saveIts.nodes[0].value.attributes.id !== 'save') {
      fail(`ax name 'Save it' first node is not #save: ${JSON.stringify(saveIts.nodes[0])}`);
    }
    if ((await axTexts(saveIts.nodes)).join(',') !== 'Save,Save it') {
      fail(`ax name 'Save it' texts wrong`);
    }
    // 3. role+name: both buttons have role `button`.
    const saveButtons = expectSuccess(
      await locate(context, ax({ role: 'button', name: 'Save it' })),
      'ax role+name',
    );
    if (saveButtons.nodes.length !== 2) {
      fail(`ax role+name returned ${saveButtons.nodes.length} nodes, expected 2`);
    }
    // 4. role+name mismatch -> empty.
    const mismatch = expectSuccess(
      await locate(context, ax({ role: 'button', name: 'Nope' })),
      'ax mismatch',
    );
    if (mismatch.nodes.length !== 0) fail(`ax mismatch returned ${JSON.stringify(mismatch.nodes)}`);
    // 5. name-only 'bar' -> the two WPT divs.
    const bars = expectSuccess(await locate(context, ax({ name: 'bar' })), 'ax name bar');
    if (bars.nodes.length !== 2 || bars.nodes.some((n) => n.value.localName !== 'div')) {
      fail(`ax name 'bar' returned ${JSON.stringify(bars.nodes)}, expected 2 divs`);
    }
    // 6. case-sensitivity: exact equality, no folding.
    const lowerName = expectSuccess(await locate(context, ax({ name: 'save it' })), 'ax lower name');
    if (lowerName.nodes.length !== 0) fail(`ax name 'save it' returned ${JSON.stringify(lowerName.nodes)}`);
    const upperRole = expectSuccess(await locate(context, ax({ role: 'Button' })), 'ax upper role');
    if (upperRole.nodes.length !== 0) fail(`ax role 'Button' returned ${JSON.stringify(upperRole.nodes)}`);
    // 7. neither role nor name -> `invalid selector` (NOT
    // `invalid argument` — the spec names a distinct code).
    expectError(await locate(context, ax({})), 'ax neither field', 'invalid selector');
    // 8. non-string fields -> `invalid argument` (parse-time).
    expectError(
      await locate(context, ax({ name: 5, role: 'button' })),
      'ax non-string name',
      'invalid argument',
    );
    expectError(await locate(context, ax({ role: 7 })), 'ax non-string role', 'invalid argument');
    // 9. unknown role is NOT an error -> empty.
    const banana = expectSuccess(await locate(context, ax({ role: 'banana' })), 'ax unknown role');
    if (banana.nodes.length !== 0) fail(`ax role 'banana' returned ${JSON.stringify(banana.nodes)}`);
    // 10. startNodes: scoped at #other, no banner lives inside
    // it — the outer banners are NOT returned. The inner button
    // IS found by name, and the start node itself is checked
    // (starting AT the button returns it).
    const other = expectSuccess(await locate(context, css('#other')), 'locateNodes #other');
    if (other.nodes.length !== 1) fail(`#other locate returned ${other.nodes.length} nodes`);
    const otherId = other.nodes[0].sharedId;
    const scopedBanner = expectSuccess(
      await locate(context, ax({ role: 'banner' }), { startNodes: [{ sharedId: otherId }] }),
      'ax startNodes banner',
    );
    if (scopedBanner.nodes.length !== 0) {
      fail(`ax startNodes banner returned ${JSON.stringify(scopedBanner.nodes)}`);
    }
    const scopedBtn = expectSuccess(
      await locate(context, ax({ name: 'Other save' }), { startNodes: [{ sharedId: otherId }] }),
      'ax startNodes name',
    );
    if (scopedBtn.nodes.length !== 1 || scopedBtn.nodes[0].value.attributes.id !== 'otherbtn') {
      fail(`ax startNodes name returned ${JSON.stringify(scopedBtn.nodes)}`);
    }
    const selfMatch = expectSuccess(
      await locate(context, ax({ name: 'Other save' }), {
        startNodes: [{ sharedId: scopedBtn.nodes[0].sharedId }],
      }),
      'ax startNodes self-match',
    );
    if (selfMatch.nodes.length !== 1 || selfMatch.nodes[0].value.attributes.id !== 'otherbtn') {
      fail(`ax startNodes self-match returned ${JSON.stringify(selfMatch.nodes)}`);
    }
    // 11. maxNodeCount caps in document order: 1 keeps the
    // header, 10 keeps all four banners.
    const capped1 = expectSuccess(
      await locate(context, ax({ role: 'banner' }), { maxNodeCount: 1 }),
      'ax maxNodeCount 1',
    );
    if (capped1.nodes.length !== 1 || capped1.nodes[0].value.localName !== 'header') {
      fail(`ax maxNodeCount 1 returned ${JSON.stringify(capped1.nodes)}`);
    }
    const capped10 = expectSuccess(
      await locate(context, ax({ role: 'banner' }), { maxNodeCount: 10 }),
      'ax maxNodeCount 10',
    );
    if (capped10.nodes.length !== 4) {
      fail(`ax maxNodeCount 10 returned ${capped10.nodes.length} nodes, expected 4`);
    }
    // 12. `generic` matches the plain div (text nodes never
    // match — the banner count above is exactly 4 despite
    // text nodes throughout the fixture).
    const plain = expectSuccess(await locate(context, css('#plain')), 'locateNodes #plain');
    if (plain.nodes.length !== 1) fail(`#plain locate returned ${plain.nodes.length} nodes`);
    const generics = expectSuccess(await locate(context, ax({ role: 'generic' })), 'ax generic');
    if (!generics.nodes.some((n) => n.sharedId === plain.nodes[0].sharedId)) {
      fail(`ax role 'generic' does not contain #plain: ${JSON.stringify(generics.nodes)}`);
    }

    // 6. unknown context / unknown locator type.
    expectError(
      await locate('9999', css('div')),
      'locateNodes unknown context',
      'no such browsing context',
    );
    expectError(
      await locate(context, { type: 'id', value: { value: 'x' } }),
      'locateNodes unknown locator',
      'invalid argument',
    );

    // 7. startNodes scoping, both shapes.
    const list1 = expectSuccess(await locate(context, css('#list1')), 'locateNodes #list1');
    if (list1.nodes.length !== 1) fail(`#list1 locate returned ${list1.nodes.length} nodes`);
    const scopedShared = expectSuccess(
      await locate(context, css('li.item'), { startNodes: [{ sharedId: list1.nodes[0].sharedId }] }),
      'locateNodes startNodes sharedId',
    );
    if (scopedShared.nodes.length !== 2) {
      fail(`startNodes sharedId returned ${scopedShared.nodes.length} nodes, expected 2 (the #list2 match must NOT appear)`);
    }
    const list2 = expectSuccess(
      await call('script.evaluate', {
        target: { context },
        expression: "document.getElementById('list2')",
        awaitPromise: false,
      }),
      'evaluate #list2',
    );
    // Tier 2: the evaluate result IS a node RemoteValue — and
    // its handle is the second startNodes shape.
    if (list2.result.type !== 'node' || typeof list2.result.handle !== 'string') {
      fail(`evaluate #list2 did not return a node RemoteValue: ${JSON.stringify(list2)}`);
    }
    const scopedHandle = expectSuccess(
      await locate(context, css('li.item'), { startNodes: [{ handle: list2.result.handle }] }),
      'locateNodes startNodes handle',
    );
    if (scopedHandle.nodes.length !== 1) {
      fail(`startNodes handle returned ${scopedHandle.nodes.length} nodes, expected 1`);
    }

    // 8. sharedId round-trip: arg AND `this`, then disown
    // (object shape AND bare-string shape).
    const x = expectSuccess(await locate(context, css('#x')), 'locateNodes #x');
    const xId = x.nodes[0].sharedId;
    const byArg = expectSuccess(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(el){ return el.textContent; })',
        arguments: [{ type: 'node', sharedId: xId }],
        awaitPromise: false,
      }),
      'callFunction node arg',
    );
    if (byArg.result.value !== 'Hello World') fail(`node-arg text is ${JSON.stringify(byArg.result)}`);
    const byThis = expectSuccess(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(){ return this.textContent; })',
        this: { type: 'node', sharedId: xId },
        arguments: [],
        awaitPromise: false,
      }),
      'callFunction node this',
    );
    if (byThis.result.value !== 'Hello World') fail(`node-this text is ${JSON.stringify(byThis.result)}`);
    expectSuccess(
      await call('script.disown', { target: { context }, handles: [{ sharedId: xId }] }),
      'script.disown sharedId',
    );
    expectError(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(el){ return el.textContent; })',
        arguments: [{ type: 'node', sharedId: xId }],
        awaitPromise: false,
      }),
      'callFunction disowned node arg',
      'no such handle',
    );
    // Bare-string disown (the shape Puppeteer's
    // destroyHandles actually sends). Disowning ONE handle
    // drops only that handle (M111: one node has one wrapper
    // per realm — and every locate mints a fresh one): #a was
    // also located by the innerText search above (`alpha`), so
    // its sharedId still resolves while that handle lives.
    const y = expectSuccess(await locate(context, css('#a')), 'locateNodes #a');
    const yHandle = y.nodes[0].handle;
    const yId = y.nodes[0].sharedId;
    expectSuccess(
      await call('script.disown', { target: { context }, handles: [yHandle] }),
      'script.disown bare string',
    );
    const stillThere = expectSuccess(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(el){ return el.textContent; })',
        arguments: [{ type: 'node', sharedId: yId }],
        awaitPromise: false,
      }),
      'callFunction node arg after one handle disowned',
    );
    if (stillThere.result.value !== 'Alpha') {
      fail(`node-arg text after disown is ${JSON.stringify(stillThere.result)}, expected "Alpha"`);
    }
    // Disowning by sharedId drops the mapping itself (the
    // documented rule — unlike a bare handle, which drops only
    // that handle).
    expectSuccess(
      await call('script.disown', { target: { context }, handles: [{ sharedId: yId }] }),
      'script.disown sharedId',
    );
    expectError(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(el){ return el.textContent; })',
        arguments: [{ type: 'node', sharedId: yId }],
        awaitPromise: false,
      }),
      'callFunction bare-disowned node arg',
      'no such handle',
    );
    // Unknown disown id -> no such handle.
    expectError(
      await call('script.disown', { target: { context }, handles: [{ sharedId: 'shared-1-999' }] }),
      'script.disown unknown',
      'no such handle',
    );

    // 9. serializationOptions maxDomDepth 0 vs 1.
    const flat = expectSuccess(
      await locate(context, css('#nested'), { serializationOptions: { maxDomDepth: 0 } }),
      'locateNodes maxDomDepth 0',
    );
    if (flat.nodes[0].value.children !== undefined) {
      fail(`maxDomDepth 0 has children: ${JSON.stringify(flat.nodes[0].value)}`);
    }
    const deep1 = expectSuccess(
      await locate(context, css('#nested'), { serializationOptions: { maxDomDepth: 1 } }),
      'locateNodes maxDomDepth 1',
    );
    const kids = deep1.nodes[0].value.children;
    if (!Array.isArray(kids) || kids.length !== 2) {
      fail(`maxDomDepth 1 children are ${JSON.stringify(kids)}, expected 2 <p> nodes`);
    }
    for (const k of kids) {
      if (k.type !== 'node' || k.value.localName !== 'p' || typeof k.sharedId !== 'string') {
        fail(`child is not a node RemoteValue: ${JSON.stringify(k)}`);
      }
      if (k.value.children !== undefined) fail(`grandchildren present at depth 1: ${JSON.stringify(k)}`);
    }

    // 10. NodeProperties shape.
    const xAgain = expectSuccess(await locate(context, css('#x')), 'locateNodes #x again');
    const v = xAgain.nodes[0].value;
    if (v.nodeType !== 1) fail(`nodeType is ${v.nodeType}, expected 1`);
    if (v.localName !== 'div') fail(`localName is ${v.localName}`);
    if (v.attributes.id !== 'x' || v.attributes.class !== 'box') {
      fail(`attributes are a map? ${JSON.stringify(v.attributes)}`);
    }
    if (v.childNodeCount !== 2) fail(`childNodeCount is ${v.childNodeCount}, expected 2 (text + span)`);
    if (v.namespaceURI !== 'http://www.w3.org/1999/xhtml') fail(`namespaceURI is ${JSON.stringify(v.namespaceURI)}`);
    if (v.nodeValue !== undefined) fail(`nodeValue is ${JSON.stringify(v.nodeValue)}, expected absent for an element`);
    if (v.shadowRoot !== undefined) fail(`shadowRoot present: ${JSON.stringify(v)}`);

    // 11. Tier 2: evaluate a DOM node -> node RemoteValue;
    // a plain object stays an object.
    const evalNode = expectSuccess(
      await call('script.evaluate', {
        target: { context },
        expression: "document.getElementById('x')",
        awaitPromise: false,
      }),
      'evaluate #x',
    );
    if (evalNode.result.type !== 'node' || evalNode.result.value.localName !== 'div') {
      fail(`evaluate #x did not return a node RemoteValue: ${JSON.stringify(evalNode)}`);
    }
    if (typeof evalNode.result.sharedId !== 'string' || typeof evalNode.result.handle !== 'string') {
      fail(`evaluate #x node has no sharedId/handle: ${JSON.stringify(evalNode.result)}`);
    }
    const evalObj = expectSuccess(
      await call('script.evaluate', {
        target: { context },
        expression: '({x: 1})',
        awaitPromise: false,
      }),
      'evaluate plain object',
    );
    if (evalObj.result.type !== 'object') {
      fail(`evaluate plain object did not stay an object: ${JSON.stringify(evalObj)}`);
    }
    const evalTitle = expectSuccess(
      await call('script.evaluate', {
        target: { context },
        expression: 'document.title',
        awaitPromise: false,
      }),
      'evaluate document.title',
    );
    if (evalTitle.result.type !== 'string' || evalTitle.result.value !== 'Locate') {
      fail(`evaluate document.title is ${JSON.stringify(evalTitle.result)}`);
    }

    // 12. M164: a node located by role+name round-trips
    // through `script.callFunction` as an argument — the
    // checkbox's `checked` property reads back.
    const checkbox = expectSuccess(
      await locate(context, ax({ role: 'checkbox', name: 'Remember me' })),
      'ax checkbox locate',
    );
    if (checkbox.nodes.length !== 1 || checkbox.nodes[0].value.localName !== 'input') {
      fail(`ax checkbox locate returned ${JSON.stringify(checkbox.nodes)}`);
    }
    const checked = expectSuccess(
      await call('script.callFunction', {
        target: { context },
        functionDeclaration: '(function(el){ return el.checked; })',
        arguments: [{ type: 'node', sharedId: checkbox.nodes[0].sharedId }],
        awaitPromise: false,
      }),
      'callFunction checkbox checked',
    );
    if (checked.result.type !== 'boolean' || checked.result.value !== false) {
      fail(`checkbox checked is ${JSON.stringify(checked.result)}, expected boolean false`);
    }

    expectSuccess(await call('browser.close', {}), 'browser.close');
    ws.close();
    console.log(JSON.stringify({ ok: true, steps: 12 }));
  } finally {
    try {
      ws.close();
    } catch {
      // Already closed.
    }
    server.kill('SIGKILL');
    fixture.close();
  }
}

main().catch((err) => {
  console.error(`[raw-bidi-locate-nodes] FAIL: ${err && err.stack ? err.stack : err}`);
  process.exit(1);
});
